/*
 * ihu-h2: the Sensus IHU 3.2 main board (Renesas R-Car H2, R8A7790) for QEMU.
 * Made to start the unit's own Windows CE 7 ROM image (image.nb0), unpacked from
 * an eMMC dump. Everything the image touches that has no model here is a logged
 * register store: see IHU_IOLOG below.
 *
 * Addresses are the R-Car H2's, read in the image's kernel.
 */
#include "qemu/osdep.h"
#include "system/runstate.h"
#include "exec/cputlb.h"
#include "qemu/units.h"
#include "qapi/error.h"
#include "qemu/error-report.h"
#include "qemu/log.h"
#include "hw/core/sysbus.h"
#include "hw/core/boards.h"
#include "hw/core/loader.h"
#include "hw/core/qdev-properties.h"
#include "hw/arm/boot.h"
#include "hw/arm/machines-qom.h"
#include "hw/intc/arm_gic.h"
#include "hw/char/serial-mm.h"
#include "hw/sd/sd.h"
#include "hw/core/irq.h"
#include "hw/misc/unimp.h"
#include "system/blockdev.h"
#include "system/block-backend.h"
#include "hw/timer/tmu012.h"
#include "chardev/char-fe.h"
#include "system/system.h"
#include "system/reset.h"
#include "system/address-spaces.h"
#include "system/physmem.h"
#include "target/arm/cpu.h"
#include <zlib.h> /* crc32 */
#include <glib/gstdio.h>
#include "ihu_map.h"

#define RAM_BASE    0x40000000u
#define ROM_PHYS    0x40b00000u     /* OEMAddressTable: VA 0x80000000 */
#define IO_BASE     0xe6000000u
#define IO_SIZE     0x1a000000u
#define EXBUS_BASE  0x18000000u     /* board logic on the expansion bus */
#define EXBUS_SIZE  0x01000000u
#define GIC_BASE    0xf1000000u
#define NUM_SPI     416
#define NSER        4

typedef struct IhuState {
    MemoryRegion io, exbus, icram;
    GHashTable *regs;       /* address -> last value written */
    bool power_let_go;          /* the kernel has begun to switch the unit off */
    GHashTable *seen;       /* address -> times logged */
    CharFrontend chr[NSER];
    qemu_irq spi[NUM_SPI];
    int iolog;              /* lines per address, IHU_IOLOG (0: none) */
    ARMCPU *cpu0;
    DeviceState *gic;
} IhuState;

static IhuState ihu;

/*
 * True when addr .. addr + len - 1 touches the two windows of registers. No
 * model moves data to or from there on the unit's word: a transfer into our
 * own registers would start the model again from inside itself.
 */
static inline bool ihu_is_io(hwaddr addr, hwaddr len)
{
    hwaddr end = addr + (len ? len - 1 : 0);

    return end < addr ||
           (addr <= (hwaddr)IO_BASE + IO_SIZE - 1 && end >= IO_BASE) ||
           (addr <= (hwaddr)EXBUS_BASE + EXBUS_SIZE - 1 && end >= EXBUS_BASE);
}

/*
 * The eMMC: MMCIF1 at 0xee220000 (interrupt 202), as mmc.dll uses it, with
 * QEMU's eMMC card behind it. Commands and their answers end at once. One
 * block is read or written through CE_DATA; all else goes through SYS-DMAC
 * channels 10 (read, DMARS 0xe2, interrupt 242) and 11 (write, 0xe1, 243).
 */
#define MMC_BASE        0xee220000u
#define MMC_SPI         170
#define DMAC_BASE       0xe6708000u     /* channel n at + n * 0x80 */
#define DMAC_NCH        15
#define DMAC_SPI        200

#define INT_DTRANE      (1u << 23)
#define INT_BUFRE       (1u << 22)
#define INT_BUFWEN      (1u << 21)
#define INT_BUFREN      (1u << 20)
#define INT_RBSYE       (1u << 17)
#define INT_CRSPE       (1u << 16)
#define INT_RSPTO       (1u << 0)
#define ACC_DMAWEN      (1u << 25)
#define ACC_DMAREN      (1u << 24)

typedef struct DmaCh {
    uint32_t sar, dar, tcr, chcr;
    uint16_t dmars;
} DmaCh;

static struct {
    SDBus bus;
    bool card;
    uint32_t cmd_set, arg, block_set, clk, buf_acc, resp[4], intr, mask;
    uint32_t left;          /* bytes of the data phase still to move */
    bool wr;                /* the data phase writes to the card */
    uint8_t fifo[512];
    uint32_t fpos, flen;
    uint8_t bustest[8];
    DmaCh ch[DMAC_NCH];
    int log;                /* IHU_MMCLOG */
} mmc;

static void mmc_irq(void)
{
    int n;

    qemu_set_irq(ihu.spi[MMC_SPI], (mmc.intr & mmc.mask) != 0);
    for (n = 0; n < DMAC_NCH; n++) {
        qemu_set_irq(ihu.spi[DMAC_SPI + n], (mmc.ch[n].chcr & 6) == 6);
    }
}

static uint32_t mmc_blksz(void)
{
    uint32_t b = mmc.block_set & 0xffff;

    return b && b <= 512 ? b : 512;
}

static void mmc_data_end(void)
{
    mmc.left = 0;
    if ((mmc.cmd_set & (1u << 16)) && mmc.card) {   /* CMD12EN */
        SDRequest r = { .cmd = 12 };
        uint8_t resp[16];

        sdbus_do_command(&mmc.bus, &r, resp, sizeof(resp));
    }
    mmc.intr |= mmc.wr ? INT_DTRANE : INT_BUFRE;
}

/* move what the DMA channels and the data phase allow */
static void mmc_dma(void)
{
    uint8_t buf[512];
    int n;

    for (n = 0; n < DMAC_NCH && mmc.left; n++) {
        DmaCh *c = &mmc.ch[n];
        bool rd = c->dmars == 0xe2 && !mmc.wr && (mmc.buf_acc & ACC_DMAREN);
        bool wr = c->dmars == 0xe1 && mmc.wr && (mmc.buf_acc & ACC_DMAWEN);

        if (!(rd || wr) || !(c->chcr & 1) || (c->chcr & 2) || !c->tcr) {
            continue;
        }
        if (wr && mmc.flen && !mmc.fpos) {
            /* a block that CE_DATA was to fill and never began */
            mmc.flen = 0;
            mmc.intr &= ~INT_BUFWEN;
        }
        /* TCR has 24 bits (mmc_write), so tcr * 4 fits and l is never 0 */
        while (c->tcr && mmc.left) {
            /*
             * A block that was begun through CE_DATA before the DMA was
             * switched on is finished first: it is block 0 of the data, and
             * for a read the card has given it already. (mmc.dll switches
             * the DMA on before the command, so it never comes here.)
             */
            uint32_t part = mmc.flen > mmc.fpos ? mmc.flen - mmc.fpos : 0;
            uint32_t l = MIN(MIN(c->tcr * 4, mmc.left), 512);

            if (part) {
                l = MIN(l, part);
            }
            if (ihu_is_io(rd ? c->dar : c->sar, l)) {
                c->chcr = (c->chcr & ~1u) | 0x80000000u;    /* address error */
                break;
            }
            if (rd) {
                if (part) {
                    memcpy(buf, mmc.fifo + mmc.fpos, l);
                } else {
                    sdbus_read_data(&mmc.bus, buf, l);
                }
                address_space_write(&address_space_memory, c->dar,
                                    MEMTXATTRS_UNSPECIFIED, buf, l);
                c->dar += l;
            } else {
                address_space_read(&address_space_memory, c->sar,
                                   MEMTXATTRS_UNSPECIFIED, buf, l);
                if (part) {
                    memcpy(mmc.fifo + mmc.fpos, buf, l);
                } else {
                    sdbus_write_data(&mmc.bus, buf, l);
                }
                c->sar += l;
            }
            c->tcr -= MIN(c->tcr, (l + 3) / 4);
            if (!part) {
                mmc.left -= l;
                continue;
            }
            mmc.fpos += l;
            if (mmc.fpos >= mmc.flen) {
                /* the whole block counts now, as in mmc_read and mmc_write */
                if (wr && (mmc.cmd_set >> 24 & 0x3f) != 19) {
                    sdbus_write_data(&mmc.bus, mmc.fifo, mmc.flen);
                }
                mmc.left -= MIN(mmc.left, mmc.flen);
                mmc.fpos = mmc.flen = 0;
                mmc.intr &= ~(INT_BUFREN | INT_BUFWEN);
            }
        }
        if (!c->tcr) {
            c->chcr |= 2;               /* TE */
        }
        if (!mmc.left) {
            mmc_data_end();
        }
    }
    mmc_irq();
}

/* the next block for CE_DATA, or room for one */
static void mmc_pio(void)
{
    if (!mmc.left || (mmc.buf_acc & (mmc.wr ? ACC_DMAWEN : ACC_DMAREN))) {
        return;
    }
    mmc.flen = MIN(mmc.left, mmc_blksz());
    mmc.fpos = 0;
    memset(mmc.fifo, 0, sizeof(mmc.fifo));
    if (mmc.wr) {
        mmc.intr |= INT_BUFWEN;
    } else {
        if ((mmc.cmd_set >> 24 & 0x3f) == 14) {
            memcpy(mmc.fifo, mmc.bustest, 8);
        } else {
            sdbus_read_data(&mmc.bus, mmc.fifo, mmc.flen);
        }
        mmc.intr |= INT_BUFREN;
    }
}

static void mmc_command(void)
{
    uint32_t c = mmc.cmd_set, idx = c >> 24 & 0x3f, rtyp = c >> 22 & 3;
    SDRequest r = { .cmd = idx, .arg = mmc.arg };
    uint8_t resp[16] = { 0 };
    size_t l = 0;
    int i;

    mmc.left = 0;
    mmc.fpos = mmc.flen = 0;
    if (!mmc.card) {
        return;                         /* no card: nothing ever ends */
    }
    if (idx == 19 || idx == 14) {
        /* the bus test: QEMU's card has none. Card state "tran". */
        resp[2] = 0x09;
        l = 4;
    } else {
        l = sdbus_do_command(&mmc.bus, &r, resp, sizeof(resp));
    }
    if (idx == 9 && l == 16 && (resp[3] & 7) > 2) {
        /* CSD TRAN_SPEED: QEMU's card says 0x0b (100 MHz), a unit mmc.dll's
         * table has not; 0x32 is 26 MHz, what eMMC cards say */
        resp[3] = 0x32;
    }
    if (mmc.log) {
        fprintf(stderr, "mmc CMD%u arg %08x set %08x blk %08x -> %zu:", idx,
                mmc.arg, c, mmc.block_set, l);
        for (i = 0; i < l; i++) {
            fprintf(stderr, " %02x", resp[i]);
        }
        fprintf(stderr, "\n");
    }
    if (rtyp && !l) {
        mmc.intr |= INT_RSPTO;
        mmc_irq();
        return;
    }
    if (l == 16) {
        for (i = 0; i < 4; i++) {
            mmc.resp[i] = ldl_be_p(resp + 4 * i);
        }
    } else {
        mmc.resp[3] = ldl_be_p(resp);
    }
    mmc.intr |= INT_CRSPE;
    if (c & (1u << 21)) {
        mmc.intr |= INT_RBSYE;
    }
    if (c & (1u << 19)) {               /* WDAT */
        uint32_t nblk = (c & (1u << 17)) ? mmc.block_set >> 16 : 1;

        mmc.wr = (c & (1u << 18)) != 0;
        mmc.left = mmc_blksz() * (nblk ? nblk : 1);
        mmc_pio();
        mmc_dma();
    }
    mmc_irq();
}

static bool mmc_read(hwaddr a, uint64_t *r, unsigned size)
{
    if (a >= DMAC_BASE && a < DMAC_BASE + DMAC_NCH * 0x80) {
        DmaCh *c = &mmc.ch[(a - DMAC_BASE) / 0x80];

        switch ((a - DMAC_BASE) & 0x7f) {
        case 0x00: *r = c->sar; return true;
        case 0x04: *r = c->dar; return true;
        case 0x08: *r = c->tcr; return true;
        case 0x0c: *r = c->chcr; return true;
        case 0x40: *r = c->dmars; return true;
        }
        return false;
    }
    if (a < MMC_BASE || a >= MMC_BASE + 0x100) {
        return false;
    }
    switch (a - MMC_BASE) {
    case 0x00: *r = size == 2 ? mmc.cmd_set & 0xffff : mmc.cmd_set; break;
    case 0x02: *r = mmc.cmd_set >> 16; break;
    case 0x08: *r = mmc.arg; break;
    case 0x14: *r = mmc.block_set; break;
    case 0x18: *r = mmc.clk; break;
    case 0x1c: *r = mmc.buf_acc; break;
    case 0x20: case 0x24: case 0x28: case 0x2c:
        *r = mmc.resp[(a - MMC_BASE - 0x20) / 4];
        break;
    case 0x34:
        *r = 0;
        if (!mmc.wr && mmc.fpos < mmc.flen) {
            *r = ldl_le_p(mmc.fifo + mmc.fpos);
            mmc.fpos += 4;
            if (mmc.fpos >= mmc.flen) {
                mmc.left -= mmc.flen;
                mmc.flen = 0;
                if (mmc.left) {
                    mmc_pio();
                } else {
                    mmc_data_end();
                }
                mmc_irq();
            }
        }
        break;
    case 0x40: *r = mmc.intr; break;
    case 0x44: *r = mmc.mask; break;
    case 0x48: *r = 0; break;           /* HOST_STS1: no command under way */
    case 0x4c: *r = 0; break;
    default:
        return false;
    }
    return true;
}

static void bt_dma(void);       /* ihu_bt.h: the Bluetooth chip's port */

static bool mmc_write(hwaddr a, uint64_t v, unsigned size)
{
    if (a >= DMAC_BASE && a < DMAC_BASE + DMAC_NCH * 0x80) {
        DmaCh *c = &mmc.ch[(a - DMAC_BASE) / 0x80];

        switch ((a - DMAC_BASE) & 0x7f) {
        case 0x00: c->sar = v; break;
        case 0x04: c->dar = v; break;
        case 0x08: c->tcr = v & 0xffffff; break;    /* 24 bits on the chip */
        case 0x0c: c->chcr = v; break;
        case 0x40: c->dmars = v; break;
        default:
            return false;
        }
        mmc_dma();
        bt_dma();
        return true;
    }
    if (a < MMC_BASE || a >= MMC_BASE + 0x100) {
        return false;
    }
    switch (a - MMC_BASE) {
    case 0x00:
        if (size == 2) {
            mmc.cmd_set = (mmc.cmd_set & 0xffff0000) | (v & 0xffff);
        } else {
            mmc.cmd_set = v;
            mmc_command();
        }
        break;
    case 0x02:
        mmc.cmd_set = (mmc.cmd_set & 0xffff) | v << 16;
        mmc_command();
        break;
    case 0x08: mmc.arg = v; break;
    case 0x14: mmc.block_set = v; break;
    case 0x18: mmc.clk = v; break;
    case 0x1c:
        mmc.buf_acc = v;
        mmc_dma();
        break;
    case 0x34:
        if (mmc.wr && mmc.fpos < mmc.flen) {
            stl_le_p(mmc.fifo + mmc.fpos, v);
            mmc.fpos += 4;
            if (mmc.fpos >= mmc.flen) {
                if ((mmc.cmd_set >> 24 & 0x3f) == 19) {
                    /* what a card answers to the three test patterns */
                    memset(mmc.bustest, 0, 8);
                    mmc.bustest[0] = mmc.fifo[0] == 0x80 ? 0x40 : ~mmc.fifo[0];
                    mmc.bustest[1] = mmc.flen == 8 ? ~mmc.fifo[1] : 0;
                } else {
                    sdbus_write_data(&mmc.bus, mmc.fifo, mmc.flen);
                }
                mmc.left -= mmc.flen;
                mmc.flen = 0;
                if (mmc.left) {
                    mmc_pio();
                } else {
                    mmc_data_end();
                }
            }
        }
        break;
    case 0x40: mmc.intr &= v; break;
    case 0x44: mmc.mask = v; break;
    case 0x7c:
        if (v & 0x80000000) {           /* software reset */
            mmc.intr = mmc.mask = mmc.left = mmc.flen = mmc.fpos = 0;
            mmc_irq();
        }
        return false;                   /* keep it in the store too */
    default:
        return false;
    }
    mmc_irq();
    return true;
}

/* the controller and its DMA channels as after power-on; the card is a QEMU
 * device and resets itself */
static void mmc_reset(void)
{
    mmc.cmd_set = mmc.arg = mmc.block_set = mmc.clk = mmc.buf_acc = 0;
    mmc.intr = mmc.mask = mmc.left = mmc.fpos = mmc.flen = 0;
    mmc.wr = false;
    memset(mmc.resp, 0, sizeof(mmc.resp));
    memset(mmc.fifo, 0, sizeof(mmc.fifo));
    memset(mmc.bustest, 0, sizeof(mmc.bustest));
    memset(mmc.ch, 0, sizeof(mmc.ch));
    mmc_irq();
}

static uint32_t cur_pc(void)
{
    return current_cpu ? ARM_CPU(current_cpu)->env.regs[15] : 0;
}

/*
 * The register store takes what the image writes, and the image writes to a
 * few thousand places. A guest that writes to every address of the window
 * would make it as large as the PC's memory, so it ends at IHU_MAXREGS
 * places: a write to a new one after that is lost, with one warning.
 */
#define IHU_MAXREGS (1u << 20)

static void ihu_reg_put(hwaddr a, uint32_t v)
{
    static bool said;
    gpointer k = GUINT_TO_POINTER((guint)a);

    if (g_hash_table_size(ihu.regs) >= IHU_MAXREGS &&
        !g_hash_table_contains(ihu.regs, k)) {
        if (!said) {
            said = true;
            warn_report("ihu: the register store is full (%u places); "
                        "further new registers read as 0", IHU_MAXREGS);
        }
        return;
    }
    g_hash_table_insert(ihu.regs, k, GUINT_TO_POINTER((guint)v));
}

static void io_log(hwaddr a, const char *what, uint64_t v, unsigned size)
{
    gpointer k = GUINT_TO_POINTER((guint)a | 0), n;
    int c;

    if (!ihu.iolog) {
        return;
    }
    n = g_hash_table_lookup(ihu.seen, k);
    c = GPOINTER_TO_INT(n);
    if (c >= ihu.iolog) {
        return;
    }
    if (!n && g_hash_table_size(ihu.seen) >= IHU_MAXREGS) {
        return;                         /* as the store: no end of new places */
    }
    g_hash_table_insert(ihu.seen, k, GINT_TO_POINTER(c + 1));
    fprintf(stderr, "io %s%u %08x %s %08" PRIx64 " pc=%08x\n", what, size,
            (unsigned)a, what[0] == 'r' ? "->" : "<-", v, cur_pc());
}

/* which debug port an address belongs to, or -1 */
static int ser_of(hwaddr a, hwaddr *off)
{
    /* SCIFB0 (the debug port), HSCIF0, SCIFB1, SCIFA1 */
    static const hwaddr base[NSER] = { 0xe6c20000, 0xe62c0000, 0xe6c30000,
                                       0xe6c50000 };
    int i;

    for (i = 0; i < NSER; i++) {
        if (a >= base[i] && a < base[i] + 0x100) {
            *off = a - base[i];
            return i;
        }
    }
    return -1;
}

/*
 * QSPI (0xe6b10000) with a serial flash, as DRF.dll uses them. The unit keeps
 * what its programs call SRAM in this flash (boot area, flags). We have no dump
 * of it: it starts erased, or from the file named in IHU_NOR, which then also
 * takes the changes.
 */
#define QSPI_BASE 0xe6b10000
#define NOR_SIZE  0x1000000

static struct {
    uint8_t spcr, spscr;
    uint16_t spcmd[4];
    uint32_t spbmul[4];
    unsigned seq, left;
    bool cs;
    uint8_t rx[64];
    unsigned rxn;
    uint8_t *mem, cmd, sr, cr;
    unsigned n;
    uint32_t addr;
    bool wel, log;
} nor;

static uint8_t nor_byte(uint8_t in)
{
    unsigned n = nor.n++;

    if (n == 0) {
        nor.cmd = in;
        if (in == 0x06) {
            nor.wel = true;
        } else if (in == 0x04) {
            nor.wel = false;
        } else if ((in == 0xc7 || in == 0x60) && nor.wel) {     /* chip erase */
            memset(nor.mem, 0xff, NOR_SIZE);
            nor.wel = false;
        }
        if (nor.log) {
            fprintf(stderr, "nor cmd %02x\n", in);
        }
        return 0xff;
    }
    switch (nor.cmd) {
    case 0x05:                          /* status: never busy */
        return nor.sr | (nor.wel ? 2 : 0);
    case 0x15:                          /* configuration */
        return nor.cr;
    case 0x01:                          /* write status, configuration */
        /* only after "write enable", as on the chip; qspi_cs_up ends it */
        if (n == 1 && nor.wel) {
            nor.sr = in & 0xfc;
        } else if (n == 2 && nor.wel) {
            nor.cr = in;
        }
        return 0xff;
    case 0x9f:
        return n == 1 ? 0xc2 : n == 2 ? 0x20 : 0x18;
    case 0x90:                          /* manufacturer, device */
        return n < 4 ? 0xff : (n & 1) ? 0x17 : 0xc2;
    case 0x03: case 0x0b: case 0x6b: case 0x02: case 0x38: case 0x20: case 0xd8:
        if (n <= 3) {
            nor.addr = (nor.addr << 8 | in) & (NOR_SIZE - 1);
            if (n == 3 && nor.log) {
                fprintf(stderr, "nor   addr %06x\n", nor.addr);
            }
            if (n == 3 && nor.wel && (nor.cmd == 0x20 || nor.cmd == 0xd8)) {
                unsigned sz = nor.cmd == 0x20 ? 0x1000 : 0x10000;

                memset(nor.mem + (nor.addr & ~(sz - 1)), 0xff, sz);
                nor.wel = false;
            }
            return 0xff;
        }
        if (nor.cmd == 0x02 || nor.cmd == 0x38) {
            if (nor.wel) {
                nor.mem[nor.addr] &= in;
                nor.addr = (nor.addr & ~0xffu) | ((nor.addr + 1) & 0xff);
            }
            return 0xff;
        }
        if (nor.cmd == 0x20 || nor.cmd == 0xd8 ||
            (n == 4 && nor.cmd != 0x03)) {
            return 0xff;                /* the dummy byte of a fast read */
        }
        in = nor.mem[nor.addr];
        nor.addr = (nor.addr + 1) & (NOR_SIZE - 1);
        return in;
    }
    return 0xff;
}

static void qspi_cs_up(void)
{
    if (nor.cs && nor.n && (nor.cmd == 0x02 || nor.cmd == 0x38 ||
                            nor.cmd == 0x01)) {
        nor.wel = false;
    }
    nor.cs = false;
}

/* the controller as after power-on and the chip deselected; what is in the
 * chip stays, and so do its two registers that are kept without power */
static void nor_reset(void)
{
    nor.spcr = nor.spscr = 0;
    memset(nor.spcmd, 0, sizeof(nor.spcmd));
    memset(nor.spbmul, 0, sizeof(nor.spbmul));
    nor.seq = nor.left = nor.rxn = nor.n = 0;
    nor.cs = nor.wel = false;
    nor.cmd = 0;
    nor.addr = 0;
}

/* one unit of the sequence: size bytes, the first on the wire is the highest */
static uint32_t qspi_unit(uint32_t tx, unsigned size, bool keep)
{
    uint32_t r = 0;
    unsigned i;

    if (!nor.cs) {
        nor.cs = true;
        nor.n = 0;
    }
    for (i = 0; i < size; i++) {
        uint8_t b = nor_byte(tx >> (8 * (size - 1 - i)));

        r = r << 8 | b;
        if (keep && nor.rxn < sizeof(nor.rx)) {
            nor.rx[nor.rxn++] = b;
        } else if (keep) {
            static bool told;

            if (!told) {
                told = true;
                warn_report("ihu nor: more than %zu received bytes were not "
                            "read; the rest is lost", sizeof(nor.rx));
            }
        }
    }
    if (nor.left) {
        nor.left--;
    }
    if (!nor.left) {
        if (!(nor.spcmd[nor.seq] & 0x80)) {     /* SSLKP */
            qspi_cs_up();
        }
        nor.seq = (nor.seq + 1) % ((nor.spscr & 3) + 1);
        nor.left = nor.spbmul[nor.seq] ? nor.spbmul[nor.seq] : 1;
    }
    return r;
}

static bool qspi_read(hwaddr a, uint64_t *r, unsigned size)
{
    bool on = nor.spcr & 0x40, rd = on && (nor.spcmd[nor.seq] & 0x10);

    if (a < QSPI_BASE || a >= QSPI_BASE + 0x30 || !nor.mem) {
        return false;
    }
    switch (a - QSPI_BASE) {
    case 0x00: *r = nor.spcr; return true;
    case 0x03: *r = 0x60 | (nor.rxn || rd ? 0x80 : 0); return true;
    case 0x04:
        if (nor.rxn >= size) {
            unsigned i;

            for (*r = 0, i = 0; i < size; i++) {
                *r = *r << 8 | nor.rx[i];
            }
            nor.rxn -= size;
            memmove(nor.rx, nor.rx + size, nor.rxn);
        } else {
            *r = rd ? qspi_unit(0, size, false) : 0;
        }
        return true;
    case 0x08: *r = nor.spscr; return true;
    case 0x10: case 0x12: case 0x14: case 0x16:
        *r = nor.spcmd[(a - QSPI_BASE - 0x10) / 2]; return true;
    case 0x1c: case 0x20: case 0x24: case 0x28:
        *r = nor.spbmul[(a - QSPI_BASE - 0x1c) / 4]; return true;
    }
    return false;
}

static bool qspi_write(hwaddr a, uint64_t v, unsigned size)
{
    if (a < QSPI_BASE || a >= QSPI_BASE + 0x30 || !nor.mem) {
        return false;
    }
    switch (a - QSPI_BASE) {
    case 0x00:
        if (!(v & 0x40) || !(nor.spcr & 0x40)) {
            if (!(v & 0x40)) {
                qspi_cs_up();
            }
            nor.seq = 0;
            nor.left = nor.spbmul[0] ? nor.spbmul[0] : 1;
            nor.rxn = 0;
        }
        nor.spcr = v;
        return true;
    case 0x04:
        if (nor.spcr & 0x40) {
            qspi_unit(v, size, !(nor.spcmd[nor.seq] & 0x60));
        }
        return true;
    case 0x08: nor.spscr = v; return true;
    case 0x10: case 0x12: case 0x14: case 0x16:
        nor.spcmd[(a - QSPI_BASE - 0x10) / 2] = v; return true;
    case 0x18:
        if (v & 0x40) {
            nor.rxn = 0;
        }
        return true;
    case 0x1c: case 0x20: case 0x24: case 0x28:
        nor.spbmul[(a - QSPI_BASE - 0x1c) / 4] = v; return true;
    }
    return false;
}

static void nor_init(void)
{
    const char *f = getenv("IHU_NOR");

    nor.log = getenv("IHU_NORLOG") != NULL;
    if (f && *f) {
        int fd = open(f, O_RDWR | O_BINARY);
        off_t len = fd < 0 ? (errno == ENOENT ? 0 : -1)
                           : lseek(fd, 0, SEEK_END);

        if (len != NOR_SIZE && len != 0) {
            error_report("IHU_NOR: %s must be new or %d bytes, and writable",
                         f, NOR_SIZE);
            exit(1);
        }
        if (len == 0) {
            /* a new chip is made whole, erased, beside the name and then
             * given the name: a file of that name is always a whole chip */
            g_autofree char *tmp = g_strdup_printf("%s.tmp", f);
            g_autofree uint8_t *ff = g_malloc(0x10000);
            int i;

            if (fd >= 0) {
                close(fd);
            }
            memset(ff, 0xff, 0x10000);
            fd = open(tmp, O_RDWR | O_CREAT | O_TRUNC | O_BINARY, 0600);
            for (i = 0; fd >= 0 && i < NOR_SIZE / 0x10000; i++) {
                if (write(fd, ff, 0x10000) != 0x10000) {
                    close(fd);
                    fd = -1;
                }
            }
            /* closed for the new name: Windows gives an open file none */
            if (fd < 0 || fsync(fd) < 0 || close(fd) < 0 ||
                g_rename(tmp, f) < 0 || (fd = open(f, O_RDWR | O_BINARY)) < 0) {
                error_report("IHU_NOR: cannot make %s", f);
                unlink(tmp);
                exit(1);
            }
        }
        nor.mem = ihu_map(fd, NOR_SIZE, false);
        if (!nor.mem) {
            error_report("IHU_NOR: cannot map %s", f);
            exit(1);
        }
        close(fd);                      /* the mapping stays */
    } else {
        nor.mem = g_malloc(NOR_SIZE);
        memset(nor.mem, 0xff, NOR_SIZE);
    }
}

/*
 * The 2D renderer of DTD.dll (0xe6ec0000, interrupt 146). It runs a list of
 * drawing commands from memory. Nothing is drawn here: every list is reported
 * as finished at once (TRA), or DTD.dll gives up after its timeout and stops
 * the kernel while it prints the registers.
 */
#define TDG_BASE 0xe6ec0000
static struct { uint32_t sr, ier; unsigned runs; QEMUTimer *t; } tdg;

static void tdg_irq(void)
{
    qemu_set_irq(ihu.spi[146 - 32], (tdg.sr & tdg.ier) != 0);
}

/* a list is finished a little after it was started, as on the chip; with
 * the end at once, a second processor can have handled it before the first
 * has begun to wait for it */
static void tdg_done(void *opaque)
{
    tdg.sr |= 1;
    tdg_irq();
}

static bool tdg_read(hwaddr a, uint64_t *r)
{
    if (a == TDG_BASE + 4) {
        *r = tdg.sr;
        return true;
    }
    if (a == TDG_BASE + 0xc) {
        *r = tdg.ier;
        return true;
    }
    return false;
}

static bool tdg_write(hwaddr a, uint64_t v)
{
    switch (a) {
    case TDG_BASE:              /* SCLR: bit 0 starts a list */
        if (v & 1) {
            if (!tdg.t) {
                tdg.t = timer_new_ns(QEMU_CLOCK_VIRTUAL, tdg_done, NULL);
            }
            timer_mod(tdg.t, qemu_clock_get_ns(QEMU_CLOCK_VIRTUAL) + 200000);
            if (!tdg.runs++ && getenv("IHU_TDGLOG")) {
                fprintf(stderr, "2dg first list\n");
            }
        }
        tdg_irq();
        return false;           /* keep the value for a read back */
    case TDG_BASE + 8:          /* SRCR */
        tdg.sr &= ~v;
        tdg_irq();
        return true;
    case TDG_BASE + 0xc:
        tdg.ier = v;
        tdg_irq();
        return true;
    }
    return false;
}

#include "ihu_tab.h"
#include "ihu_du.h"
#include "ihu_lvs.h"
#include "ihu_sub.h"
#include "ihu_sata.h"
#include "ihu_bt.h"
#include "ihu_eth.h"
#include "ihu_apix.h"
#include "ihu_usb.h"
#include "ihu_pad.h"
#include "ihu_snd.h"
#include "ihu_vcp.h"
#include "ihu_fdp.h"

/*
 * The RAM disk: DMARDSK.dll keeps a disk of 1 GiB in the memory above 4 GiB
 * (0x1_c0000000) and never touches it itself: every block goes through
 * channel 1 of the DMA controller, with the top address bits in registers of
 * their own. It writes source, destination and a count of bytes, starts the
 * channel and polls the control register for "end" (bit 1) or "error"
 * (bit 31); no interrupt (read: DMARDSK.dll ef311c00, ef311fd0).
 */
#define RD_BASE     0x1c0000000ull
#define RD_SIZE     0x40000000u
#define RD_CH       0xe6708080u

static struct {
    MemoryRegion ram;
    uint32_t r[0x30 / 4];
    uint64_t n, bytes;
} rd;

static bool rd_reg(hwaddr a)
{
    switch (a - RD_CH) {
    case 0x10: case 0x14: case 0x20: case 0x24: case 0x28: case 0x2c:
        return true;
    }
    return false;
}

static bool rd_read(hwaddr a, uint64_t *r)
{
    if (!rd_reg(a)) {
        return false;
    }
    *r = rd.r[(a - RD_CH) / 4];
    return true;
}

static bool rd_write(hwaddr a, uint64_t v)
{
    static uint8_t buf[0x1000];

    if (!rd_reg(a)) {
        return false;
    }
    rd.r[(a - RD_CH) / 4] = v;
    if (a == RD_CH + 0x2c && (v & 1)) {
        uint64_t src = (uint64_t)rd.r[0x10 / 4] << 32 | rd.r[0x20 / 4];
        uint64_t dst = (uint64_t)rd.r[0x14 / 4] << 32 | rd.r[0x24 / 4];
        uint32_t left = rd.r[0x28 / 4];

        /* no more than the disk in one go, and never our own registers:
         * the channel reports an address error, which the driver looks for */
        if (left > RD_SIZE || ihu_is_io(src, left) || ihu_is_io(dst, left)) {
            rd.r[0x2c / 4] = (rd.r[0x2c / 4] & ~1u) | 0x80000000u;
            return true;
        }
        rd.n++;
        rd.bytes += left;
        while (left) {
            uint32_t n = MIN(left, sizeof(buf));

            physical_memory_read(src, buf, n);
            physical_memory_write(dst, buf, n);
            src += n;
            dst += n;
            left -= n;
        }
        rd.r[0x20 / 4] = src;
        rd.r[0x24 / 4] = dst;
        rd.r[0x28 / 4] = 0;
        rd.r[0x2c / 4] |= 2;            /* TE */
    }
    return true;
}

/* the channel's registers as after power-on; what is on the disk is memory
 * and stays (whether a unit's survives a restart is open) */
static void rd_reset(void)
{
    memset(rd.r, 0, sizeof(rd.r));
}

static uint64_t io_read(void *opaque, hwaddr off, unsigned size)
{
    hwaddr a = (uintptr_t)opaque + off, so, w = a;
    gpointer v;
    uint64_t r = 0;
    unsigned sh = 0;
    int s = ser_of(a, &so);

    if (sub_read(a, &r) || lvs_read(a, &r) || bt_read(a, &r) || rd_read(a, &r) ||
        sata_read(a, &r) || eth_read(a, &r) || apix_read(a, &r) ||
        usb_read(a, &r) || snd_read(a, &r) || vcp_read(a, &r) || fdp_read(a, &r)) {
        return r;
    }
    if (s == 1) {                       /* HSCIF: SCFSR, SCFDR */
        if (so == 0x10) {
            return 0x0060;              /* TEND | TDFE */
        }
        if (so == 0x1c) {
            return 0;
        }
    } else if (s >= 0) {                /* SCIFA/SCIFB: SCASSR, SCAFDR */
        if (so == 0x14) {
            return 0x0060;
        }
        if (so == 0x1c) {
            return 0;
        }
    }
    if (mmc_read(a, &r, size) || qspi_read(a, &r, size) || tdg_read(a, &r) ||
        du_read(a, &r)) {
        return r;
    }
    if (g_hash_table_lookup_extended(ihu.regs, GUINT_TO_POINTER((guint)a),
                                     NULL, &v)) {
        r = GPOINTER_TO_UINT(v);
    } else if (a & 3) {
        /* nothing was written at this very address: it is a byte or a half
         * of the word it lies in, and reads as that part of the word */
        w = a & ~(hwaddr)3;
        sh = 8 * (a & 3);
        r = GPOINTER_TO_UINT(g_hash_table_lookup(ihu.regs,
                                                 GUINT_TO_POINTER((guint)w)));
    }
    switch (w) {
    case 0xe6180000:        /* SYSC SYSCSR: ready for power on and off */
        return 3u >> sh;
    case 0xe6180004:        /* SYSC SYSCISR: every request is done */
        return 0xffffffffu >> sh;
    case 0xe605400c:        /* GPIO4 INDT: pin 27 high, or SYS.dll's PIOThread
                             * raises an exception (it reads pin 0x9b) */
        r |= 1u << 27;
        r |= lvs_pin() ? 1u << 2 : 0;       /* pin 0x82: the display has a touch */
        break;
    case 0xe605500c:        /* GPIO5 INDT: pin 0xb3, the same on other boards */
        r |= lvs_pin() ? 1u << 19 : 0;
        break;
    }
    r >>= sh;
    io_log(a, "r", r, size);
    if (vcp_mine(a)) {
        vcp_log(a, "r", r);
    }
    return r;
}

/*
 * The serial ports' output goes out by the line, or 5 ms after its first
 * character: the unit writes half a million of them in a start, and one
 * write() each took the processor's thread 3 % of its time. Both ends hold
 * the BQL.
 */
static struct {
    uint8_t b[256];
    int n;
    QEMUTimer *t;
} ser_out[NSER];

static void ser_flush(void *opaque)
{
    int s = (uintptr_t)opaque;

    if (ser_out[s].n) {
        qemu_chr_fe_write_all(&ihu.chr[s], ser_out[s].b, ser_out[s].n);
        ser_out[s].n = 0;
    }
}

static void ser_flush_all(Notifier *n, void *data)
{
    for (int s = 0; s < NSER; s++) {
        ser_flush((void *)(uintptr_t)s);
    }
}

static Notifier ser_exit;

static void ser_put(int s, uint8_t c)
{
    ser_out[s].b[ser_out[s].n++] = c;
    if (c == '\n' || ser_out[s].n == sizeof(ser_out[s].b)) {
        ser_flush((void *)(uintptr_t)s);
    } else if (ser_out[s].n == 1) {
        timer_mod(ser_out[s].t, qemu_clock_get_ms(QEMU_CLOCK_REALTIME) + 5);
    }
}

static void io_write(void *opaque, hwaddr off, uint64_t val, unsigned size)
{
    hwaddr a = (uintptr_t)opaque + off, so;
    int s = ser_of(a, &so);

    if (sub_write(a, val) || lvs_write(a, val) || bt_write(a, val) ||
        rd_write(a, val) ||
        sata_write(a, val) || eth_write(a, val) || apix_write(a, val) ||
        snd_write(a, val)) {
        return;
    }
    if (s >= 0 && so == (s == 1 ? 0x0c : s == 3 ? 0x20 : 0x40)) {
        ser_put(s, val);
        return;
    }
    if (mmc_write(a, val, size) || qspi_write(a, val, size) ||
        tdg_write(a, val) || du_write(a, val)) {
        return;
    }
    ihu_reg_put(a, val);
    io_log(a, "w", val, size);
    if (vcp_mine(a)) {
        vcp_log(a, "w", val);
        vcp_write(a, val);
        fdp_write(a, val);
    }
    /*
     * The unit lets go of its own power: the kernel sets bit 15 at
     * e6150990 and then takes pin 12 of GPIO4 down (notes/shutdown.md).
     * After an orderly shutdown the car leaves it off, and the machine
     * ends; otherwise it was a restart, and the car powers it again.
     */
    if (a == 0xe6150990 && (val & 0x8000)) {
        ihu.power_let_go = true;
    } else if (a == 0xe6054008 && ihu.power_let_go && !(val & 0x1000)) {
        ihu.power_let_go = false;
        if (sub_off) {
            info_report("ihu: the unit has shut down and switched itself off");
            qemu_system_shutdown_request(SHUTDOWN_CAUSE_GUEST_SHUTDOWN);
        } else {
            info_report("ihu: the unit switched itself off without a shutdown: started again");
            qemu_system_reset_request(SHUTDOWN_CAUSE_GUEST_RESET);
        }
    }
    if (a >= 0xe6180040 && a < 0xe6180400) {
        /* SYSC power domains: PWRSR shows what PWRONCR/PWROFFCR asked for */
        hwaddr d = a & ~0x3fu;

        if ((a & 0x3f) == 0x0c) {
            ihu_reg_put(d, (uint32_t)val << 4);
        } else if ((a & 0x3f) == 0x04) {
            ihu_reg_put(d, val);
        }
        g_hash_table_remove(ihu.regs, GUINT_TO_POINTER((guint)a));
    }
    if (a == 0xec5200e4) {  /* MLB MADR: the transfer is done at once (MCTL) */
        ihu_reg_put(0xec5200e0, 1);
    }
}

static const MemoryRegionOps io_ops = {
    .read = io_read,
    .write = io_write,
    .endianness = DEVICE_LITTLE_ENDIAN,
    .valid = { .min_access_size = 1, .max_access_size = 4, .unaligned = true },
    .impl = { .min_access_size = 1, .max_access_size = 4, .unaligned = true },
};

#include "ihu_gl.h"

/*
 * The other three cores. The kernel does not start them: it expects them
 * where the boot loader left them, asleep, and wakes each with interrupt 1
 * of the software kind after it has put the address to go on at into the
 * on-chip memory at 0xe6304028 (nk.exe 8001323c; the entry is 80016f34,
 * which sets up the rest itself). The loader is not ours, so this is our own
 * few instructions in its place, at the start of that memory.
 */
#define ICRAM_BASE  0xe6300000u
#define ICRAM_SIZE  0x10000

static const uint32_t park[] = {
    0xe59f002c,     /*        ldr  r0, gicc                         */
    0xe3a010ff,     /*        mov  r1, #0xff                        */
    0xe5801004,     /*        str  r1, [r0, #4]   ; priority mask   */
    0xe3a01001,     /*        mov  r1, #1                           */
    0xe5801000,     /*        str  r1, [r0]       ; interface on    */
    0xe59f201c,     /*        ldr  r2, mailbox                      */
    0xe320f003,     /* loop:  wfi                                   */
    0xe590100c,     /*        ldr  r1, [r0, #0xc] ; take it         */
    0xe5801010,     /*        str  r1, [r0, #0x10]; and end it      */
    0xe5923000,     /*        ldr  r3, [r2]                         */
    0xe3530000,     /*        cmp  r3, #0                           */
    0x0afffff9,     /*        beq  loop                             */
    0xe12fff13,     /*        bx   r3                               */
    0xf1002000,     /* gicc                                         */
    0xe6304028,     /* mailbox                                      */
};

static void ihu_reset(void *opaque)
{
    ARMCPU *cpu = opaque;

    cpu_reset(CPU(cpu));
    if (cpu == ihu.cpu0) {
        cpu_set_pc(CPU(cpu), ROM_PHYS);
        memcpy(memory_region_get_ram_ptr(&ihu.icram), park, sizeof(park));
    } else {
        cpu_set_pc(CPU(cpu), ICRAM_BASE);
    }
}

/*
 * A reset of the whole machine; the first one is the start. Every stand-in
 * goes back to what it is at power-on, or the unit's second start would
 * meet half a frame on a serial link, interrupts of the first life, and no
 * clock message and no woken touch driver, which are sent once after a
 * start. The store goes first: a stand-in may put its start values there.
 */
static void ihu_machine_reset(void *opaque)
{
    g_hash_table_remove_all(ihu.regs);
    sub_reset();
    lvs_reset();
    bt_reset();
    du_reset();
    mmc_reset();
    nor_reset();
    rd_reset();
    sata_reset();
    eth_reset();
    apix_reset();
    snd_reset();
    gl_reset();
    if (tdg.t) {
        timer_del(tdg.t);
    }
    tdg.sr = tdg.ier = 0;
    tdg_irq();
    /* no address to go on at: a core that wakes for another reason sleeps
     * again (the kernel writes it before it sends the interrupt) */
    memset((uint8_t *)memory_region_get_ram_ptr(&ihu.icram) +
           (park[ARRAY_SIZE(park) - 1] - ICRAM_BASE), 0, 4);
}

#ifdef _WIN32
/*
 * Windows has no SIGTERM. `ihu` asks this program to end by an event with its
 * process number in the name (tool/src/sys.rs, ask_to_end).
 */
static DWORD WINAPI ihu_end_wait(void *event)
{
    if (WaitForSingleObject(event, INFINITE) == WAIT_OBJECT_0) {
        qemu_system_shutdown_request(SHUTDOWN_CAUSE_HOST_SIGNAL);
    }
    return 0;
}

static void ihu_end_init(void)
{
    g_autofree char *name = g_strdup_printf("Local\\ihu-end-%lu",
                                            GetCurrentProcessId());
    HANDLE event = CreateEventA(NULL, TRUE, FALSE, name);
    HANDLE t = event ? CreateThread(NULL, 0, ihu_end_wait, event, 0, NULL)
                     : NULL;

    if (t) {
        CloseHandle(t);
    } else {
        warn_report("ihu: this program can only be ended the hard way");
    }
}
#endif

static void ihu_h2_init(MachineState *machine)
{
    MemoryRegion *sysmem = get_system_memory();
    unsigned smp = machine->smp.cpus;
    DeviceState *gic;
    SysBusDevice *gicbus;
    const char *e = getenv("IHU_IOLOG");
    int n;

#ifdef _WIN32
    ihu_end_init();
#endif
    ihu.iolog = e ? atoi(e) : 2;
    vcp.log = getenv("IHU_VCPLOG") ? atoi(getenv("IHU_VCPLOG")) : 0;
    vcp.version = getenv("IHU_VCPVER") ? strtoul(getenv("IHU_VCPVER"), NULL, 0) : 0;
    ihu.regs = g_hash_table_new(NULL, NULL);
    ihu.seen = g_hash_table_new(NULL, NULL);

    for (n = 0; n < smp; n++) {
        Object *o = object_new(machine->cpu_type);

        object_property_set_bool(o, "has_el3", false, NULL);
        /*
         * No performance monitor: the unit's system does not touch it, and
         * with it QEMU takes its big lock twice at every return from an
         * exception (IHU_PMU=on keeps it, for comparing).
         */
        if (!getenv("IHU_PMU")) {
            object_property_set_bool(o, "pmu", false, NULL);
        }
        if (object_property_find(o, "has_el2")) {
            object_property_set_bool(o, "has_el2", false, NULL);
        }
        object_property_set_int(o, "reset-cbar", GIC_BASE, &error_abort);
        qdev_realize(DEVICE(o), NULL, &error_fatal);
        if (n == 0) {
            ihu.cpu0 = ARM_CPU(o);
        }
        gl_init_cpu(ARM_CPU(o));
        qemu_register_reset(ihu_reset, ARM_CPU(o));
    }

    /* more would lie over the registers from IO_BASE on, and which of the
     * two the image then reaches is not ours to say */
    if (machine->ram_size > IO_BASE - RAM_BASE) {
        error_report("ihu-h2: at most %u MiB of memory (-m): the registers "
                     "begin above it", (unsigned)((IO_BASE - RAM_BASE) / MiB));
        exit(1);
    }
    memory_region_add_subregion(sysmem, RAM_BASE, machine->ram);
    memory_region_init_ram(&ihu.icram, NULL, "ihu-icram", ICRAM_SIZE,
                           &error_fatal);
    memory_region_add_subregion(sysmem, ICRAM_BASE, &ihu.icram);
    memory_region_init_ram(&rd.ram, NULL, "ihu-ramdisk", RD_SIZE,
                           &error_fatal);
    memory_region_add_subregion(sysmem, RD_BASE, &rd.ram);

    memory_region_init_io(&ihu.io, NULL, &io_ops, (void *)(uintptr_t)IO_BASE,
                          "ihu-io", IO_SIZE);
    memory_region_add_subregion_overlap(sysmem, IO_BASE, &ihu.io, -10);
    memory_region_init_io(&ihu.exbus, NULL, &io_ops,
                          (void *)(uintptr_t)EXBUS_BASE, "ihu-exbus",
                          EXBUS_SIZE);
    memory_region_add_subregion_overlap(sysmem, EXBUS_BASE, &ihu.exbus, -10);

    gic = qdev_new(TYPE_ARM_GIC);
    qdev_prop_set_uint32(gic, "revision", 2);
    qdev_prop_set_uint32(gic, "num-cpu", smp);
    qdev_prop_set_uint32(gic, "num-irq", NUM_SPI + 32);
    qdev_prop_set_bit(gic, "has-security-extensions", false);
    gicbus = SYS_BUS_DEVICE(gic);
    sysbus_realize_and_unref(gicbus, &error_fatal);
    sysbus_mmio_map(gicbus, 0, GIC_BASE + 0x1000);
    sysbus_mmio_map(gicbus, 1, GIC_BASE + 0x2000);
    for (n = 0; n < NUM_SPI; n++) {
        ihu.spi[n] = qdev_get_gpio_in(gic, n);
        ihu.gic = gic;
    }
    for (n = 0; n < smp; n++) {
        DeviceState *c = DEVICE(qemu_get_cpu(n));
        int ppi = NUM_SPI + n * 32;

        sysbus_connect_irq(gicbus, n, qdev_get_gpio_in(c, ARM_CPU_IRQ));
        sysbus_connect_irq(gicbus, n + smp, qdev_get_gpio_in(c, ARM_CPU_FIQ));
        qdev_connect_gpio_out(c, GTIMER_PHYS, qdev_get_gpio_in(gic, ppi + 30));
        qdev_connect_gpio_out(c, GTIMER_VIRT, qdev_get_gpio_in(gic, ppi + 27));
        qdev_connect_gpio_out(c, GTIMER_HYP, qdev_get_gpio_in(gic, ppi + 26));
        qdev_connect_gpio_out(c, GTIMER_SEC, qdev_get_gpio_in(gic, ppi + 29));
    }

    /* TMU0: three channels, SPI 136..138 */
    tmu012_init(sysmem, 0xe61e0000, TMU012_FEAT_3CHAN, 10000000,
                ihu.spi[136], ihu.spi[137], ihu.spi[138], NULL);

    for (n = 0; n < NSER; n++) {
        qemu_chr_fe_init(&ihu.chr[n], serial_hd(n), &error_abort);
        ser_out[n].t = timer_new_ms(QEMU_CLOCK_REALTIME, ser_flush,
                                    (void *)(uintptr_t)n);
    }
    ser_exit.notify = ser_flush_all;
    qemu_add_exit_notifier(&ser_exit);
    nor_init();
    du_init(machine);
    sub_init();
    lvs_init();
    bt_init();
    sata_init();
    eth_init();
    usb_init();
    snd_init();
    /* the eMMC: -drive if=sd,file=DSK0.img,format=raw,snapshot=on */
    {
        DriveInfo *di = drive_get(IF_SD, 0, 0);

        mmc.log = getenv("IHU_MMCLOG") != NULL;
        /* a bus needs a device to hang on; this one is mapped nowhere */
        DeviceState *holder = qdev_new(TYPE_UNIMPLEMENTED_DEVICE);

        qdev_prop_set_string(holder, "name", "ihu-mmc");
        qdev_prop_set_uint64(holder, "size", 0x100);
        qbus_init(&mmc.bus, sizeof(mmc.bus), TYPE_SD_BUS, holder, "sd-bus");
        sysbus_realize_and_unref(SYS_BUS_DEVICE(holder), &error_fatal);
        if (di) {
            DeviceState *card = qdev_new(TYPE_EMMC);

            qdev_prop_set_drive_err(card, "drive", blk_by_legacy_dinfo(di),
                                    &error_fatal);
            qdev_realize_and_unref(card, BUS(&mmc.bus), &error_fatal);
            mmc.card = true;
        }
    }

    /* the 16550 that COM16550.dll ("SCI4:") drives; its interrupt is not
     * known yet */
    serial_mm_init(sysmem, 0x18000400, 1, NULL, 115200, serial_hd(NSER),
                   DEVICE_LITTLE_ENDIAN);

    {
        /*
         * With more than one processor Windows CE asks all of them to empty
         * their TLBs about 17000 times a second. machine/qemu-shootdown.patch
         * does that without stopping them all (docs/architecture.md, "Speed").
         * IHU_SHOOT=off gives QEMU's own way, for comparing.
         */
        const char *v = getenv("IHU_SHOOT");

        tcg_ihu_shootdown = !(v && !strcmp(v, "off"));
    }

    /*
     * What the boot loader leaves in low RAM for the system. The record at
     * 0x400bfc00 is read by SYS.dll for ssbmode.exe: flag, two more words and
     * the inverted sum; 0x206 is SNAPSHOT_FLG_FORCE_NORMAL_BOOT (IHU_SSBFLAG).
     */
    {
        const char *f = getenv("IHU_SSBFLAG");
        uint32_t w[4] = { f ? strtoul(f, NULL, 0) : 0x206, 0, 0, 0 };

        w[3] = ~(w[0] + w[1] + w[2]);
        rom_add_blob_fixed("ihu-ssbflag", w, sizeof(w), 0x400bfc00);
    }

    /* after the processors' own, which put the parking code back */
    qemu_register_reset(ihu_machine_reset, NULL);

    tab_load();
    if (machine->kernel_filename) {
        const char *g = getenv("IHU_GL");
        gchar *image;
        gsize size;

        if (!g_file_get_contents(machine->kernel_filename, &image, &size,
                                 NULL) || size > 256 * MiB) {
            error_report("cannot load %s", machine->kernel_filename);
            exit(1);
        }
        if (ROM_PHYS - RAM_BASE + size > machine->ram_size) {
            error_report("ihu-h2: %s does not fit into the memory (-m)",
                         machine->kernel_filename);
            exit(1);
        }
        /* the graphics stand-in changes 318 instructions of this copy */
        if (!(g && !strcmp(g, "off")) && !gl_patch((uint8_t *)image, size, g)) {
            warn_report("ihu-gl: no table for this image (IHU_TAB; `ihu "
                        "import` makes it), so the graphics stand-in is off");
        }
        rom_add_blob_fixed("ihu-image", image, size, ROM_PHYS);
        g_free(image);
    }
}

static void ihu_h2_machine_init(MachineClass *mc)
{
    static const char * const valid_cpu_types[] = {
        ARM_CPU_TYPE_NAME("cortex-a15"),
        NULL
    };

    mc->desc = "Sensus IHU 3.2 (R-Car H2), for the unit's own Windows CE image";
    mc->init = ihu_h2_init;
    mc->max_cpus = 4;
    mc->default_cpu_type = ARM_CPU_TYPE_NAME("cortex-a15");
    mc->valid_cpu_types = valid_cpu_types;
    mc->default_ram_size = 2 * GiB;
    mc->default_ram_id = "ihu.ram";
    mc->ignore_memory_transaction_failures = true;
}

DEFINE_MACHINE_ARM("ihu-h2", ihu_h2_machine_init)
