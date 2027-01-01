/*
 * The unit's Ethernet: R-Car "ETHER" (0xee700000, GIC 194) as
 * celan_felic_r8a7790.dll ("FELIC" in the log) uses it. On a car this port
 * goes, through a switch chip, to the VCM (the car's modem, 198.18.32.1;
 * the unit is 198.18.34.1/16).
 *
 * The controller: the E-DMAC block at +0x200 (EDMR reset, EDTRR and EDRRR
 * start sending and receiving, TDLAR and RDLAR the two rings, EESR and
 * EESIPR the interrupt) and the MAC at +0x300 (ECMR, the address in MAHR and
 * MALR, PIR: the PHY's management pins, driven bit by bit).
 *
 * A ring is a row of 16-byte entries in the unit's memory: status, lengths
 * (the buffer's size in the high half, the frame's length in the low one),
 * the buffer's physical address, a spare word. Bit 31 of the status gives
 * the entry to the controller, bit 30 marks the last entry of the ring,
 * bits 29 and 28 the first and last piece of a frame.
 *
 * The frames go to QEMU's network (`ihu run`: -netdev or -nic). Without one the
 * cable is unplugged.
 *
 * Before the driver uses the controller it wants three more things (read in
 * the driver, ee026280 and ee028518):
 * - a pin of the board's own logic on the expansion bus (bank 6: direction
 *   at 0x18000700, output at 0x18000710, input at 0x18000720; pin 0xc0, the
 *   PHY's reset, must read back as written);
 * - the switch chip between the unit and the car's network, a LAN9303 by
 *   its registers, on I2C bus 2 (0xe6530000) at address 0x0a: a register is
 *   a byte (its address / 4) and four data bytes, highest first. HW_CFG
 *   (0x1d) must show "ready", INT_STS (0x16) is cleared by writing ones, and
 *   the PHYs of its ports are reached through PMI_DATA (0x29) and
 *   PMI_ACCESS (0x2a);
 * - a PHY at address 0 on the management pins, an SMSC LAN87xx by the IDs
 *   the driver expects (2: 0x0007, 3: 0xc0xx); its register 1 gives the
 *   link and 31 the speed (0x18 in bits 2 to 4: 100 Mbit, full duplex).
 */
#include "net/net.h"

#define ETH_BASE    0xee700000
#define ETH_IRQ     194

enum {
    ETH_EDMR = 0x200, ETH_EDTRR = 0x208, ETH_EDRRR = 0x210, ETH_TDLAR = 0x218,
    ETH_RDLAR = 0x220, ETH_EESR = 0x228, ETH_EESIPR = 0x230,
    ETH_ECMR = 0x300, ETH_ECSR = 0x310, ETH_ECSIPR = 0x318, ETH_PIR = 0x320,
    ETH_PSR = 0x328,
};
#define ETH_ACT     0x80000000u     /* the entry is the controller's */
#define ETH_DLE     0x40000000u     /* last entry of the ring */
#define ETH_FP1     0x20000000u     /* first piece of a frame */
#define ETH_FP0     0x10000000u     /* last piece */
#define EESR_TWB    0x40000000u     /* a sent entry asked for an interrupt */
#define EESR_ECI    0x00400000u     /* the MAC has a cause (ECSR) to report */
#define EESR_FTC    0x00200000u     /* frame sent */
#define EESR_TDE    0x00100000u     /* nothing more to send */
#define EESR_FRC    0x00040000u     /* frame received */
#define EESR_RDE    0x00020000u     /* no entry for a received frame */
#define ECMR_TE     0x00000020u
#define ECMR_RE     0x00000040u

static struct {
    NICState *nic;
    NICConf conf;
    MemReentrancyGuard guard;
    bool log;
    uint32_t reg[0x100];            /* +0x000 to +0x3fc */
    uint32_t tx, rx;                /* the next entry of each ring */
    uint64_t n_tx, n_rx, n_drop, n_full;
    uint32_t rx_was;
    bool seq;
    /* the PHY's management pins */
    uint32_t pir;
    uint64_t mdio_in;               /* the bits the unit clocked out */
    int mdio_ones, mdio_bit;        /* preamble seen; position in a frame */
    uint16_t mdio_out, phy[32];
    bool mdio_read, mdio_ours;      /* a read; a frame for our PHY (address 0) */
    int mdio_reg;
    /* the board's pins, the I2C bus and the switch chip behind it */
    uint32_t pins;
    uint32_t icmcr, icmsr, icmar, icrxtx;
    bool i2c_read, i2c_last;
    bool i2c_on;                    /* the chip answered this transfer's address */
    bool i2c_tx;                    /* ICRXTX was written and not yet sent */
    bool i2c_ee;                    /* it is with the Bluetooth EEPROM */
    uint16_t ee_at;
    int i2c_n;                      /* bytes of this transfer so far */
    uint8_t sw_reg;
    uint32_t sw_val, csr[256];
    uint16_t sw_phy[32][32];
    uint64_t n_i2c;
} eth;

#define ETH_R(off)  eth.reg[(off) >> 2]

static void eth_irq(void)
{
    /* ECI is no latch: it is up while ECSR has a cause that ECSIPR lets
     * through, and nothing but clearing ECSR takes it down */
    if (ETH_R(ETH_ECSR) & ETH_R(ETH_ECSIPR)) {
        ETH_R(ETH_EESR) |= EESR_ECI;
    } else {
        ETH_R(ETH_EESR) &= ~EESR_ECI;
    }
    qemu_set_irq(ihu.spi[ETH_IRQ - 32],
                 (ETH_R(ETH_EESR) & ETH_R(ETH_EESIPR)) != 0);
}

static bool eth_link(void)
{
    return eth.nic && !qemu_get_queue(eth.nic)->link_down &&
           qemu_get_queue(eth.nic)->peer;
}

/* ---- sending ---- */

static void eth_send(void)
{
    uint8_t frame[2048];
    uint32_t d[4] = { 0 }, n = 0, guard = 0;
    bool inside = false, drop = false, bad = false;

    if (!ETH_R(ETH_TDLAR)) {
        return;
    }
    if (!eth.tx) {
        eth.tx = ETH_R(ETH_TDLAR);
    }
    while (guard++ < 4096) {
        uint32_t st, len, buf;

        if (ihu_is_io(eth.tx, 16)) {
            bad = true;                     /* a ring in our own registers */
            break;
        }
        physical_memory_read(eth.tx, d, 16);
        st = le32_to_cpu(d[0]);
        len = le32_to_cpu(d[1]) >> 16;
        buf = le32_to_cpu(d[2]);
        if (!(st & ETH_ACT)) {
            bad = inside;                   /* a frame without its end */
            break;
        }
        if (st & ETH_FP1) {
            n = 0;
            drop = false;
        }
        inside = true;
        if (n + len > sizeof(frame) || ihu_is_io(buf, len)) {
            drop = bad = true;              /* no frame is that long */
        } else if (!drop) {
            physical_memory_read(buf, frame + n, len);
            n += len;
        }
        if (st & ETH_FP0) {
            if (!drop) {
                if (n < 60) {
                    memset(frame + n, 0, 60 - n);
                    n = 60;
                }
                if (eth.nic && (ETH_R(ETH_ECMR) & ECMR_TE)) {
                    qemu_send_packet(qemu_get_queue(eth.nic), frame, n);
                }
                eth.n_tx++;
                if (eth.log) {
                    fprintf(stderr, "eth tx %u bytes to %02x:%02x:%02x:%02x:"
                            "%02x:%02x type %02x%02x\n", n, frame[0],
                            frame[1], frame[2], frame[3], frame[4], frame[5],
                            frame[12], frame[13]);
                }
            }
            n = 0;
            inside = drop = false;
            ETH_R(ETH_EESR) |= EESR_FTC;
        }
        if (st & 0x04000000) {              /* TWBI */
            ETH_R(ETH_EESR) |= EESR_TWB;
        }
        st &= ~(ETH_ACT | 0x0800ffffu);     /* done, no error */
        d[0] = cpu_to_le32(st);
        physical_memory_write(eth.tx, d, 4);
        eth.tx = (st & ETH_DLE) ? ETH_R(ETH_TDLAR) : eth.tx + 16;
    }
    if (bad) {
        /* the chip's word for an entry it cannot send */
        ETH_R(ETH_EESR) |= EESR_TDE;
    }
    ETH_R(ETH_EDTRR) = 0;
    eth_irq();
}

/* ---- receiving ---- */

/*
 * Receiving is on. Whether the ring has room is not asked here but when a
 * frame comes (eth_receive), as the chip does: it finds the ring full with a
 * frame in its hands, says so (RDE) and stops receiving (EDRRR 0).
 */
static bool eth_can_receive(NetClientState *nc)
{
    return (ETH_R(ETH_ECMR) & ECMR_RE) && (ETH_R(ETH_EDRRR) & 1) &&
           ETH_R(ETH_RDLAR);
}

/* the frames QEMU kept for us while we could not take them */
static void eth_flush(void)
{
    if (eth.nic && eth_can_receive(qemu_get_queue(eth.nic))) {
        qemu_flush_queued_packets(qemu_get_queue(eth.nic));
    }
}

static ssize_t eth_receive(NetClientState *nc, const uint8_t *buf, size_t size)
{
    static const uint8_t bcast[6] = { 255, 255, 255, 255, 255, 255 };
    uint8_t mac[6] = {
        ETH_R(0x3c0) >> 24, ETH_R(0x3c0) >> 16, ETH_R(0x3c0) >> 8,
        ETH_R(0x3c0), ETH_R(0x3c8) >> 8, ETH_R(0x3c8),
    };
    uint8_t padded[60];
    uint32_t d[4] = { 0 }, first = ETH_FP1, total = size, guard = 0;
    size_t at = 0;

    if (!eth_can_receive(nc)) {
        return 0;                           /* QEMU keeps it: eth_flush */
    }
    /* ours, broadcast, multicast; all of them in promiscuous mode */
    if (size < 14 || (!(ETH_R(ETH_ECMR) & 1) && !(buf[0] & 1) &&
                      memcmp(buf, mac, 6) && memcmp(buf, bcast, 6))) {
        return size;
    }
    if (size < 60) {
        memcpy(padded, buf, size);
        memset(padded + size, 0, 60 - size);
        buf = padded;
        total = size = 60;
    }
    if (!eth.rx) {
        eth.rx = ETH_R(ETH_RDLAR);
    }
    eth.rx_was = eth.rx;
    while (at < size) {
        uint32_t st, room, addr, n;

        if (ihu_is_io(eth.rx, 16)) {
            st = 0;                         /* a ring in our own registers */
        } else {
            physical_memory_read(eth.rx, d, 16);
            st = le32_to_cpu(d[0]);
        }
        if (!(st & ETH_ACT) || guard++ >= 4096) {
            /*
             * The ring is full. Receiving stops and the driver is told; it
             * turns receiving on again after it has emptied entries
             * (ee0258f8, at its end), and that brings the frames back that
             * QEMU kept meanwhile. A frame that found the ring full at its
             * first entry is kept too (the chip would lose it); one that was
             * partly stored is lost, as before.
             */
            ETH_R(ETH_EDRRR) = 0;
            ETH_R(ETH_EESR) |= EESR_RDE;
            eth_irq();
            if (!at && guard <= 4096) {
                eth.n_full++;
                return 0;
            }
            eth.n_drop++;
            return size;
        }
        room = le32_to_cpu(d[1]) >> 16;
        addr = le32_to_cpu(d[2]);
        n = MIN(room, size - at);
        if (!ihu_is_io(addr, n)) {
            physical_memory_write(addr, buf + at, n);
        }
        at += n;
        st = (st & ETH_DLE) | first | (at == size ? ETH_FP0 : 0) |
             ((buf[0] & 1) ? 0x80 : 0);     /* to a group address */
        d[0] = cpu_to_le32(st);
        d[1] = cpu_to_le32((room << 16) | (at == size ? total : 0));
        physical_memory_write(eth.rx, d, 8);
        first = 0;
        eth.rx = (st & ETH_DLE) ? ETH_R(ETH_RDLAR) : eth.rx + 16;
    }
    eth.n_rx++;
    if (eth.seq && size >= 54 && buf[12] == 8 && buf[13] == 0 && buf[23] == 6) {   /* IHU_ETHSEQ: each TCP frame */
        int ih = (buf[14] & 15) * 4;
        uint32_t tl = lduw_be_p(buf + 16) - ih, sum = 6 + tl;   /* the TCP checksum: pseudo header and segment */
        for (uint32_t i = 0; i < 8; i += 2) {
            sum += lduw_be_p(buf + 26 + i);
        }
        for (uint32_t i = 0; i + 1 < tl && 14 + ih + i + 1 < size; i += 2) {
            sum += lduw_be_p(buf + 14 + ih + i);
        }
        if ((tl & 1) && 14 + ih + tl <= size) {
            sum += buf[14 + ih + tl - 1] << 8;
        }
        sum = (sum & 0xffff) + (sum >> 16);
        sum = (sum & 0xffff) + (sum >> 16);
        fprintf(stderr, "ethseq %" PRId64 " seq %u len %u at %08x next %08x sum %s frame %zu ip %u\n",
                qemu_clock_get_us(QEMU_CLOCK_REALTIME), ldl_be_p(buf + 14 + ih + 4),
                tl - ((buf[14 + ih + 12] >> 4) * 4), eth.rx_was, eth.rx, sum == 0xffff ? "ok" : "BAD",
                size, lduw_be_p(buf + 16));
    }
    if (eth.log) {
        fprintf(stderr, "eth rx %zu bytes from %02x:%02x:%02x:%02x:%02x:%02x "
                "type %02x%02x\n", size, buf[6], buf[7], buf[8], buf[9],
                buf[10], buf[11], buf[12], buf[13]);
    }
    ETH_R(ETH_EESR) |= EESR_FRC;
    eth_irq();
    return size;
}

static void eth_link_changed(NetClientState *nc)
{
    ETH_R(ETH_ECSR) |= 4;                   /* LCHNG; ECI if ECSIPR asks */
    eth_irq();
}

static NetClientInfo eth_info = {
    .type = NET_CLIENT_DRIVER_NIC,
    .size = sizeof(NICState),
    .can_receive = eth_can_receive,
    .receive = eth_receive,
    .link_status_changed = eth_link_changed,
};

/* ---- the PHY's management pins (PIR: bit 0 clock, bit 1 the unit drives
 * the data pin, bit 2 the bit it sends, bit 3 the bit it reads) ---- */

static uint16_t eth_phy_read(int reg)
{
    bool up = eth_link();

    switch (reg) {
    /* reset and "negotiate again" are over at once: both bits clear themselves */
    case 0: return eth.phy[0] & ~0x8200;
    case 1: return 0x7809 | (up ? 0x0024 : 0);      /* link, negotiation done */
    case 2: return 0x0007;                          /* an SMSC LAN8710 */
    case 3: return 0xc0f1;
    case 4: return eth.phy[4] ? eth.phy[4] : 0x01e1;
    case 5: return up ? 0x45e1 : 0;                 /* the partner: 100 full */
    case 6: return up ? 1 : 0;
    case 31: return 0x1040 | (up ? 0x18 : 0);       /* 100 Mbit, full duplex */
    default: return eth.phy[reg];
    }
}

/* one bit from the unit, at a rising clock edge */
static void eth_mdio_clock(bool driving, bool bit)
{
    if (eth.mdio_bit < 0) {
        /* between frames: a row of ones, then 0 1 starts a frame */
        if (driving && bit) {
            eth.mdio_ones++;
        } else if (driving && eth.mdio_ones >= 1) {
            eth.mdio_bit = 1;
            eth.mdio_in = 0;
        } else {
            eth.mdio_ones = 0;
        }
        eth.pir |= 8;
        return;
    }
    eth.mdio_in = eth.mdio_in << 1 | (driving && bit);
    eth.mdio_bit++;
    if (eth.mdio_bit == 14) {
        /* start (2), operation (2), PHY (5), register (5) */
        eth.mdio_read = ((eth.mdio_in >> 10) & 3) == 2;
        eth.mdio_reg = eth.mdio_in & 31;
        /* the PHY is at address 0, the only one the driver asks (its frames
         * carry no other: ee025f48, ee025fc0). At any other address nobody
         * drives the pin: a read gives all ones, a write goes nowhere. */
        eth.mdio_ours = ((eth.mdio_in >> 5) & 31) == 0;
        eth.mdio_out = eth.mdio_ours ? eth_phy_read(eth.mdio_reg) : 0xffff;
    }
    if (eth.mdio_bit > 14 && eth.mdio_read) {
        /* the driver gives one clock to turn around, then reads 16 bits */
        int i = eth.mdio_bit - 16;

        eth.pir = (eth.pir & ~8u) |
                  (i >= 0 && i < 16 && !(eth.mdio_out >> (15 - i) & 1) ? 0 : 8);
    }
    if (eth.mdio_bit == 32) {
        if (!eth.mdio_ours) {
            /* not for our PHY */
        } else if (!eth.mdio_read) {
            eth.phy[eth.mdio_reg] = eth.mdio_in & 0xffff;
            if (eth.log) {
                fprintf(stderr, "eth phy %d <- %04x\n", eth.mdio_reg,
                        eth.phy[eth.mdio_reg]);
            }
        } else if (eth.log) {
            fprintf(stderr, "eth phy %d -> %04x\n", eth.mdio_reg,
                    eth.mdio_out);
        }
        eth.mdio_bit = -1;
        eth.mdio_ones = 0;
    }
}

/* ---- the switch chip (LAN9303) and the I2C bus it is on ---- */

static uint16_t sw_phy_read(int phy, int reg)
{
    bool up = eth_link();

    switch (reg) {
    case 1: return 0x7809 | (up ? 0x0024 : 0);
    case 2: return 0x0007;
    case 3: return 0xc0d1;
    case 31: return 0x1040 | (up ? 0x18 : 0);
    default: return eth.sw_phy[phy][reg];
    }
}

static uint32_t sw_read(uint8_t reg)
{
    switch (reg) {
    case 0x14: return 0x93030000;           /* the chip's name */
    case 0x1d: return 0x08000000;           /* HW_CFG: ready */
    case 0x2a: return eth.csr[reg] & ~1u;   /* PMI_ACCESS: never busy */
    default: return eth.csr[reg];
    }
}

static void sw_write(uint8_t reg, uint32_t v)
{
    if (eth.log) {
        fprintf(stderr, "eth switch %02x <- %08x\n", reg, v);
    }
    switch (reg) {
    case 0x16:                              /* INT_STS: written to clear */
        eth.csr[reg] &= ~v;
        break;
    case 0x2a: {
        int phy = v >> 11 & 31, r = v >> 6 & 31;

        eth.csr[reg] = v;
        if (v & 2) {
            eth.sw_phy[phy][r] = eth.csr[0x29];
        } else {
            eth.csr[0x29] = sw_phy_read(phy, r);
        }
        break;
    }
    default:
        eth.csr[reg] = v;
        break;
    }
}

#define I2C_BASE    0xe6530000
#define I2C_MAT     0x01
#define I2C_MDR     0x02
#define I2C_MDE     0x08
#define I2C_MST     0x10
#define I2C_MNR     0x40

/* the address was sent: the chip answers at 0x0a, and the EEPROM with the
 * Bluetooth settings (ihu_bt.h) at its own */
static void i2c_start(void)
{
    eth.n_i2c++;
    eth.i2c_ee = eth.icmar >> 1 == BT_EEPROM;
    if (eth.icmar >> 1 != 0x0a && !eth.i2c_ee) {
        /* nobody answers: the controller says so and ends the transfer with
         * a stop of its own, which it reports like any other */
        eth.icmsr |= I2C_MNR | I2C_MST;
        eth.i2c_on = eth.i2c_read = false;
        return;
    }
    eth.i2c_on = true;
    eth.i2c_read = eth.icmar & 1;
    eth.i2c_last = false;
    if (eth.i2c_read) {
        eth.sw_val = sw_read(eth.sw_reg);
        eth.i2c_n = 0;
    } else {
        eth.i2c_n = 0;
    }
    eth.icmsr |= I2C_MAT | (eth.i2c_read ? 0 : I2C_MDE);
}

/* the driver cleared "data sent": the byte in ICRXTX goes out */
static void i2c_sent(void)
{
    if (eth.icmcr & 2) {                    /* stop asked for */
        eth.icmsr |= I2C_MST;
        return;
    }
    /* only a byte the driver put into ICRXTX goes out: clearing "data sent"
     * for a start alone (a driver that wrote its last byte the time before)
     * sends none */
    if (eth.i2c_tx) {
        eth.i2c_tx = false;
        if (eth.i2c_ee) {
            eth.ee_at = eth.ee_at << 8 | (eth.icrxtx & 0xff);
        } else if (eth.i2c_n == 0) {
            eth.sw_reg = eth.icrxtx;
            eth.sw_val = 0;
        } else if (eth.i2c_n <= 4) {
            eth.sw_val = eth.sw_val << 8 | (eth.icrxtx & 0xff);
            if (eth.i2c_n == 4) {
                sw_write(eth.sw_reg, eth.sw_val);
            }
        }
        if (eth.i2c_n < 5) {
            eth.i2c_n++;
        }
    }
    if (eth.icmcr & 1) {                    /* a start is still asked for */
        i2c_start();
    } else {
        eth.icmsr |= I2C_MDE;
    }
}

/* the driver cleared "data received": the next byte comes */
static void i2c_next(void)
{
    if (eth.i2c_last) {
        eth.icmsr |= I2C_MST;
        return;
    }
    eth.icrxtx = eth.i2c_ee ? bt_eeprom(eth.ee_at++) :
                 eth.i2c_n < 4 ? eth.sw_val >> (24 - 8 * eth.i2c_n) & 0xff
                               : 0xff;
    if (eth.i2c_n < 5) {
        eth.i2c_n++;
    }
    eth.icmsr |= I2C_MDR;
    if (eth.icmcr & 2) {                    /* stop: this byte is the last */
        eth.i2c_last = true;
        eth.icmsr |= I2C_MST;
    }
}

/*
 * I2C bus 1 has the chip with the certificate a phone wants to see before it
 * starts CarPlay. Ours answers every transfer at once and has nothing: the
 * certificate's length reads 0. With nobody at that address the unit's
 * CarPlay program tries 50 times, and each time the driver looks at the
 * status register for 100 ms without a pause, in the middle of the start.
 */
#define I2C1_BASE   0xe6518000
#define I2C1_CERT   0x10

static uint32_t i2c1_mar;

static bool i2c_reg_read(hwaddr a, uint64_t *r)
{
    if (i2c1_mar >> 1 == I2C1_CERT) {
        if (a == I2C1_BASE + 0x0c) {
            *r = I2C_MAT | I2C_MDR | I2C_MDE | I2C_MST;
            return true;
        }
        if (a == I2C1_BASE + 0x24) {
            *r = 0;
            return true;
        }
    }
    switch (a) {
    case I2C_BASE + 0x04: *r = eth.icmcr & ~0x20u; return true;
    case I2C_BASE + 0x0c: *r = eth.icmsr; return true;
    case I2C_BASE + 0x20: *r = eth.icmar; return true;
    case I2C_BASE + 0x24: *r = eth.icrxtx; return true;
    case 0x18000700: *r = 0; return true;   /* all pins read at the input */
    case 0x18000710: case 0x18000720: *r = eth.pins; return true;
    }
    return false;
}

static bool i2c_reg_write(hwaddr a, uint64_t v)
{
    if (a == I2C1_BASE + 0x20) {
        i2c1_mar = v & 0xff;
        return false;                       /* it reads back */
    }
    switch (a) {
    case I2C_BASE + 0x04: {
        bool start = (v & 1) && !(eth.icmcr & 1);

        eth.icmcr = v;
        if (start) {
            i2c_start();
        }
        return true;
    }
    case I2C_BASE + 0x0c: {
        uint32_t cleared = eth.icmsr & ~v;

        eth.icmsr &= v;                     /* a 0 clears */
        if (!eth.i2c_on) {
            /* no transfer under way (the address was not answered) */
        } else if (!eth.i2c_read && (cleared & I2C_MDE)) {
            i2c_sent();
        } else if (eth.i2c_read && (cleared & (I2C_MDR | I2C_MAT))) {
            /* after the address, and after each byte that was read */
            if ((cleared & I2C_MDR) || eth.i2c_n == 0) {
                i2c_next();
            }
        }
        return true;
    }
    case I2C_BASE + 0x20: eth.icmar = v; return true;
    case I2C_BASE + 0x24:
        eth.icrxtx = v;
        eth.i2c_tx = true;
        return true;
    case 0x18000710: eth.pins = v; return true;
    }
    return false;
}

/* ---- registers ---- */

static bool eth_read(hwaddr a, uint64_t *r)
{
    uint32_t off = a - ETH_BASE;

    if (i2c_reg_read(a, r)) {
        return true;
    }
    if (a < ETH_BASE || off >= 0x400) {
        return false;
    }
    switch (off) {
    case ETH_PIR:
        *r = eth.pir;
        break;
    case ETH_PSR:
        *r = eth_link();
        break;
    default:
        *r = ETH_R(off);
        break;
    }
    return true;
}

static bool eth_write(hwaddr a, uint64_t v)
{
    uint32_t off = a - ETH_BASE;

    if (i2c_reg_write(a, v)) {
        return true;
    }
    if (a < ETH_BASE || off >= 0x400) {
        return false;
    }
    switch (off) {
    case ETH_EDMR:
        if (v & 1) {                        /* reset; over at once */
            memset(eth.reg, 0, sizeof(eth.reg));
            eth.tx = eth.rx = 0;
            v = 0;
            eth_irq();
        }
        ETH_R(off) = v;
        break;
    case ETH_TDLAR:
        ETH_R(off) = v;
        eth.tx = v;
        break;
    case ETH_RDLAR:
        ETH_R(off) = v;
        eth.rx = v;
        eth_flush();
        break;
    case ETH_EDTRR:
        ETH_R(off) = v;
        if (v) {
            eth_send();
        }
        break;
    case ETH_EDRRR:
        ETH_R(off) = v & 1;
        eth_flush();
        break;
    case ETH_EESR:
        ETH_R(off) &= ~v;                   /* written to clear */
        eth_irq();
        if (v & (EESR_FRC | EESR_RDE)) {
            eth_flush();                    /* the driver has seen the ring */
        }
        break;
    case ETH_EESIPR:
        ETH_R(off) = v;
        eth_irq();
        break;
    case ETH_ECSR:
        ETH_R(off) &= ~v;
        eth_irq();                          /* ECI follows */
        break;
    case ETH_ECSIPR:
        ETH_R(off) = v;
        eth_irq();
        break;
    case ETH_ECMR:
        ETH_R(off) = v;
        eth_flush();
        break;
    case ETH_PIR:
        if ((v & 1) && !(eth.pir & 1)) {
            eth.pir = (eth.pir & 8) | (v & 7);
            eth_mdio_clock(v & 2, v & 4);
        } else {
            eth.pir = (eth.pir & 8) | (v & 7);
        }
        break;
    default:
        ETH_R(off) = v;
        break;
    }
    return true;
}

static void eth_exit(void)
{
    if (eth.n_tx || eth.n_rx || eth.n_drop) {
        fprintf(stderr, "eth: %" PRIu64 " frames sent, %" PRIu64
                " received, %" PRIu64 " dropped, %" PRIu64 " times the ring was full, %"
                PRIu64 " I2C transfers\n",
                eth.n_tx, eth.n_rx, eth.n_drop, eth.n_full, eth.n_i2c);
    }
}

/*
 * Power-on, for the machine's reset: controller, PHY, switch chip, the I2C
 * bus and the board's pins as at the start, the interrupt down, and the
 * frames QEMU kept for the unit thrown away (they were for the system that
 * ran before).
 */
static void eth_reset(void)
{
    i2c1_mar = 0;
    memset(eth.reg, 0, sizeof(eth.reg));
    eth.tx = eth.rx = 0;
    eth.pir = 8;
    eth.mdio_in = 0;
    eth.mdio_ones = 0;
    eth.mdio_bit = -1;
    eth.mdio_out = 0;
    eth.mdio_read = eth.mdio_ours = false;
    eth.mdio_reg = 0;
    memset(eth.phy, 0, sizeof(eth.phy));
    eth.phy[0] = 0x3100;
    eth.pins = 0;
    eth.icmcr = eth.icmsr = eth.icmar = eth.icrxtx = 0;
    eth.i2c_read = eth.i2c_last = eth.i2c_on = eth.i2c_tx = false;
    eth.i2c_ee = false;
    eth.ee_at = 0;
    eth.i2c_n = 0;
    eth.sw_reg = 0;
    eth.sw_val = 0;
    memset(eth.csr, 0, sizeof(eth.csr));
    memset(eth.sw_phy, 0, sizeof(eth.sw_phy));
    eth_irq();
    if (eth.nic) {
        /* receiving is off now, so nothing is delivered: all is dropped */
        qemu_flush_or_purge_queued_packets(qemu_get_queue(eth.nic), true);
    }
}

static void eth_init(void)
{
    NICInfo *nd = qemu_find_nic_info("ihu-eth", true, NULL);

    eth.log = getenv("IHU_ETHLOG") != NULL;
    eth.seq = getenv("IHU_ETHSEQ") != NULL;
    eth.mdio_bit = -1;
    eth.pir = 8;
    eth.phy[0] = 0x3100;
    if (nd) {
        eth.conf.macaddr = nd->macaddr;
        eth.conf.peers.ncs[0] = nd->netdev;
        eth.conf.peers.queues = 1;
        nd->instantiated = 1;
        eth.nic = qemu_new_nic(&eth_info, &eth.conf, "ihu-eth", "ihu-eth0",
                               &eth.guard, NULL);
    }
    atexit(eth_exit);
}
