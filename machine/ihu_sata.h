/*
 * The unit's hard disk: R-Car SATA0 (0xee300000, GIC 137) as k.ata_hdd.dll
 * (ATA_HDD.dll, "ATAHDD" in the log) uses it, with one ATA disk behind it.
 *
 * Read from the driver (eef33ed4 issue, eef33b98 wait, eef34148 PIO,
 * eef384fc DMA): task file at +0x100 (data, 16 bit) to +0x11c (command and
 * status), alternate status and device control at +0x138, the bus master's
 * control at +0x180 (bit 0 starts), its status at +0x184 (bit 4 device
 * interrupt, bit 6 transfer done, 0x104 errors; written to clear), the
 * interrupt mask at +0x188, the address of the transfer table at +0x198
 * (pairs of physical address and byte count, bit 0 of the address ends it),
 * SControl at +0x1408.
 *
 * The disk is the file named in IHU_HDD (raw, whole sectors; `ihu mkhdd` makes
 * one with the nine partitions NHDDMounter wants); writes go to the file
 * unless IHU_HDD_RO is set, which forgets them at the end. Without IHU_HDD
 * there is no disk: the driver waits 12 s and the unit says "Storage
 * unavailable".
 *
 * The passwords (ATA security). The driver looks at "security enabled" in
 * the identification: on a disk without it sets a master and a user
 * password, on one with it unlocks with the user password, then the master
 * one (eef358a0). The state is the standard's: passwords are kept and
 * compared, a disk with a user password is locked after power-on, five wrong
 * tries end the unlocking until the next power-on, freezing refuses changes.
 * With a disk that keeps its writes the state is kept too, in the file
 * `<disk>.sec` beside it; with IHU_HDD_RO it lives in memory and is forgotten
 * like the writes.
 * One thing is ours and not a disk's: a disk file without a `.sec` file has
 * no password, whatever was done to the file before (a copy of a disk file
 * without its `.sec` file is an unlocked disk).
 */
#define SATA_BASE   0xee300000
#define SATA_IRQ    137

static struct {
    uint8_t *img;
    uint64_t sectors;
    size_t bytes;
    int fd;                     /* of a disk that keeps its writes, else -1 */
    bool log, ro;
    char *sec_file;             /* where the passwords are kept, or NULL */
    uint32_t ctl1, st, ien, dtb, scon;
    /* task file: [0] the value, [1] the one before it (the HOB) */
    uint8_t feat[2], nsec[2], lbal[2], lbam[2], lbah[2], dev, status, error, devctl;
    uint8_t cmd;
    uint8_t buf[512];
    int pos;                    /* in buf */
    uint64_t lba;
    uint32_t left;              /* sectors of a PIO or DMA transfer */
    int dir;                    /* 0 none, 1 PIO to host, 2 PIO from host, 3 DMA */
    uint8_t mult;               /* sectors in a block of READ/WRITE MULTIPLE */
    /* security: a user password is set; locked; frozen; master password
     * capability "maximum"; ERASE PREPARE was the command before */
    bool sec_on, sec_locked, sec_frozen, sec_max, sec_prep;
    int sec_tries;              /* wrong passwords still allowed */
    uint16_t sec_rev;           /* master password revision, word 92 */
    uint8_t sec_user[32], sec_master[32];
    uint64_t n_rd, n_wr;
} sata;

static void sata_irq(void)
{
    qemu_set_irq(ihu.spi[SATA_IRQ - 32], (sata.st & sata.ien) != 0);
}

static void sata_done(uint8_t err)
{
    sata.status = 0x50 | (err ? 1 : 0);         /* DRDY, DSC */
    sata.error = err;
    sata.dir = 0;
    sata.st |= 0x10;
    sata_irq();
}

static void sata_put16(int w, uint16_t v)
{
    sata.buf[2 * w] = v;
    sata.buf[2 * w + 1] = v >> 8;
}

static void sata_str(int w, const char *s, int len)
{
    for (int i = 0; i < len; i++) {
        char c = *s ? *s++ : ' ';
        sata.buf[2 * w + (i ^ 1)] = c;          /* ATA strings: bytes swapped */
    }
}

static void sata_identify(void)
{
    uint8_t sum = 0;

    memset(sata.buf, 0, 512);
    sata_put16(0, 0x0040);
    sata_put16(1, 16383);
    sata_put16(3, 16);
    sata_put16(6, 63);
    sata_str(10, "IHUEMU0001", 20);
    sata_str(23, "1.0", 8);
    sata_str(27, "IHU emulated disk", 40);
    sata_put16(47, 0x8001);                     /* blocks of one sector only */
    sata_put16(49, 0x0f00);                     /* LBA, DMA, IORDY */
    sata_put16(53, 0x0007);
    sata_put16(59, sata.mult ? 0x0100 | sata.mult : 0);
    sata_put16(60, MIN(sata.sectors, 0x0fffffff));
    sata_put16(61, MIN(sata.sectors, 0x0fffffff) >> 16);
    sata_put16(63, 0x0007);
    sata_put16(64, 0x0003);
    sata_put16(76, 0x0006);                     /* SATA gen 1 and 2 */
    sata_put16(80, 0x01f0);                     /* ATA-8 */
    sata_put16(82, 0x746b);                     /* SMART, security, write cache, ... */
    sata_put16(83, 0x7d09);                     /* 48 bit, flush, APM */
    sata_put16(84, 0x4003);
    sata_put16(85, 0x7469 | (sata.sec_on ? 2 : 0));
    sata_put16(86, 0x3c09);
    sata_put16(87, 0x4003);
    sata_put16(88, 0x203f);                     /* UDMA 5, selected */
    sata_put16(89, 1);                          /* erasing takes 2 minutes */
    sata_put16(91, 0x0080);
    sata_put16(92, sata.sec_rev);               /* master password revision */
    sata_put16(100, sata.sectors);
    sata_put16(101, sata.sectors >> 16);
    sata_put16(102, sata.sectors >> 32);
    sata_put16(106, 0x4000);                    /* one logical sector a physical one */
    sata_put16(128, 1 | (sata.sec_on ? 2 : 0) | (sata.sec_locked ? 4 : 0) |
               (sata.sec_frozen ? 8 : 0) | (sata.sec_tries ? 0 : 0x10) |
               (sata.sec_max ? 0x100 : 0));
    sata_put16(217, 1);                         /* not rotating */
    sata.buf[510] = 0xa5;
    for (int i = 0; i < 511; i++) {
        sum += sata.buf[i];
    }
    sata.buf[511] = -sum;
}

static void sata_smart_data(void)
{
    uint8_t sum = 0;

    memset(sata.buf, 0, 512);
    sata.buf[0] = 0x10;
    /* attribute 194, temperature: 30 degrees */
    sata.buf[2] = 194;
    sata.buf[3] = 0x22;
    sata.buf[5] = 100;
    sata.buf[6] = 100;
    sata.buf[7] = 30;
    for (int i = 0; i < 511; i++) {
        sum += sata.buf[i];
    }
    sata.buf[511] = -sum;
}

static void sata_pio_in(void)
{
    sata.pos = 0;
    sata.dir = 1;
    sata.status = 0x58;                         /* DRDY, DSC, DRQ */
    sata.st |= 0x10;
    sata_irq();
}

static void sata_pio_out(void)
{
    sata.pos = 0;
    sata.dir = 2;
    sata.status = 0x58;
}

static uint64_t sata_lba48(void)
{
    return (uint64_t)sata.lbah[1] << 40 | (uint64_t)sata.lbam[1] << 32 |
           (uint64_t)sata.lbal[1] << 24 | sata.lbah[0] << 16 |
           sata.lbam[0] << 8 | sata.lbal[0];
}

static uint64_t sata_lba28(void)
{
    return (sata.dev & 0xf) << 24 | sata.lbah[0] << 16 | sata.lbam[0] << 8 |
           sata.lbal[0];
}

static void sata_set_lba(uint64_t l)
{
    sata.lbal[0] = l;
    sata.lbam[0] = l >> 8;
    sata.lbah[0] = l >> 16;
    sata.lbal[1] = l >> 24;
    sata.lbam[1] = l >> 32;
    sata.lbah[1] = l >> 40;
}

static bool sata_range(void)
{
    if (sata.lba + sata.left > sata.sectors) {
        sata_done(0x10);                        /* IDNF */
        return false;
    }
    return true;
}

/* what a disk shows in its registers after a reset: "an ATA disk" */
static void sata_signature(void)
{
    sata.nsec[0] = sata.lbal[0] = 1;
    sata.nsec[1] = sata.lbal[1] = 0;
    sata.lbam[0] = sata.lbam[1] = sata.lbah[0] = sata.lbah[1] = 0;
    sata.dev = 0;
    sata.status = 0x50;
    sata.error = 1;
    sata.dir = 0;
    sata.st &= ~0x10u;
    sata_irq();
}

/* ---- security ---- */

#define SATA_SEC_MAGIC  "IHUSEC1\n"
#define SATA_SEC_SIZE   80

/* magic (8), flags (bit 0 user password set, bit 1 level maximum), a spare
 * byte, the master password's revision (2, low byte first), the user and the
 * master password (32 each), four spare bytes */
static void sata_sec_save(void)
{
    uint8_t b[SATA_SEC_SIZE] = { 0 };
    GError *e = NULL;

    if (!sata.sec_file) {
        return;
    }
    memcpy(b, SATA_SEC_MAGIC, 8);
    b[8] = (sata.sec_on ? 1 : 0) | (sata.sec_max ? 2 : 0);
    b[10] = sata.sec_rev;
    b[11] = sata.sec_rev >> 8;
    memcpy(b + 12, sata.sec_user, 32);
    memcpy(b + 44, sata.sec_master, 32);
    /* written beside the name and renamed: never half a file */
    if (!g_file_set_contents(sata.sec_file, (const char *)b, sizeof(b), &e)) {
        warn_report("IHU_HDD: the passwords are not kept: %s", e->message);
        g_error_free(e);
    }
}

static void sata_sec_load(void)
{
    g_autofree char *b = NULL;
    gsize n = 0;

    sata.sec_rev = 0xfffe;
    if (!sata.sec_file) {
        return;
    }
    if (!g_file_get_contents(sata.sec_file, &b, &n, NULL)) {
        return;                         /* no file: a disk without password */
    }
    if (n != SATA_SEC_SIZE || memcmp(b, SATA_SEC_MAGIC, 8)) {
        error_report("IHU_HDD: %s is not a password file of ours",
                     sata.sec_file);
        exit(1);
    }
    sata.sec_on = b[8] & 1;
    sata.sec_max = b[8] & 2;
    sata.sec_rev = (uint8_t)b[10] | (uint8_t)b[11] << 8;
    memcpy(sata.sec_user, b + 12, 32);
    memcpy(sata.sec_master, b + 44, 32);
}

/* the password in the sector the unit sent: is it the right one? */
static bool sata_sec_match(bool master_ok)
{
    bool master = sata.buf[0] & 1;

    if (master && !master_ok) {
        return false;
    }
    return !memcmp(sata.buf + 2, master ? sata.sec_master : sata.sec_user, 32);
}

static void sata_sec_wrong(void)
{
    if (sata.sec_tries) {
        sata.sec_tries--;
    }
}

/* SECURITY ERASE UNIT: every sector reads as zeros afterwards */
static void sata_erase(void)
{
    if (sata.ro) {
        /* fresh pages in place of the private copy; the file is not ours
         * to change */
        sata.img = ihu_map_zeros(sata.img, sata.bytes);
        if (!sata.img) {
            error_report("IHU_HDD: cannot erase the disk in memory");
            exit(1);
        }
        return;
    }
#ifdef FALLOC_FL_PUNCH_HOLE
    if (!fallocate(sata.fd, FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE, 0,
                   sata.bytes)) {
        return;
    }
#endif
    memset(sata.img, 0, sata.bytes);
}

/* the sector with the password of a security command has come */
static void sata_sec_data(void)
{
    bool master = sata.buf[0] & 1;
    uint16_t rev = sata.buf[34] | sata.buf[35] << 8;

    switch (sata.cmd) {
    case 0xf1:                                  /* SET PASSWORD */
        if (master) {
            memcpy(sata.sec_master, sata.buf + 2, 32);
            if (rev != 0 && rev != 0xffff) {
                sata.sec_rev = rev;
            }
        } else {
            memcpy(sata.sec_user, sata.buf + 2, 32);
            sata.sec_max = sata.buf[1] & 1;
            sata.sec_on = true;
        }
        sata_sec_save();
        break;
    case 0xf2:                                  /* UNLOCK */
        /* the master password opens the disk only at the level "high" */
        if (!sata_sec_match(!sata.sec_max)) {
            sata_sec_wrong();
            sata_done(0x04);
            return;
        }
        sata.sec_locked = false;
        sata.sec_tries = 5;
        break;
    case 0xf6:                                  /* DISABLE PASSWORD */
        if (!sata.sec_on) {
            break;
        }
        if (!sata_sec_match(!sata.sec_max)) {
            sata_done(0x04);
            return;
        }
        sata.sec_on = sata.sec_max = false;
        sata_sec_save();
        break;
    case 0xf4:                                  /* ERASE UNIT */
        /* with either password; the master one is the way back from a lost
         * user password at the level "maximum" */
        if (sata.sec_on && !sata_sec_match(true)) {
            sata_sec_wrong();
            sata_done(0x04);
            return;
        }
        sata_erase();
        sata.sec_on = sata.sec_locked = sata.sec_max = false;
        sata.sec_tries = 5;
        sata_sec_save();
        break;
    }
    sata_done(0);
}

static void sata_command(uint8_t c)
{
    bool ext = false, prep = sata.sec_prep;

    sata.cmd = c;
    sata.error = 0;
    sata.sec_prep = false;
    sata.st &= ~0x10;
    sata_irq();
    if (sata.log) {
        fprintf(stderr, "sata cmd %02x feat %02x n %02x%02x lba %012" PRIx64
                " dev %02x\n", c, sata.feat[0], sata.nsec[1], sata.nsec[0],
                sata_lba48(), sata.dev);
    }
    if (!sata.img) {
        return;
    }
    switch (c) {
    case 0xec:                                  /* IDENTIFY DEVICE */
        sata_identify();
        sata_pio_in();
        sata.left = 0;
        return;
    case 0x25: case 0x35: case 0x24: case 0x34: case 0x42:
    case 0x39: case 0x29: case 0x3d:
        ext = true;
        /* fall through */
    case 0xc8: case 0xca: case 0x20: case 0x30: case 0x40:
    case 0xc4: case 0xc5:
        /* a locked disk gives and takes no sector; READ/WRITE MULTIPLE only
         * after SET MULTIPLE MODE */
        if (sata.sec_locked ||
            ((c == 0xc4 || c == 0xc5 || c == 0x29 || c == 0x39) &&
             !sata.mult)) {
            sata_done(0x04);
            return;
        }
        if (ext) {
            sata.lba = sata_lba48();
            sata.left = sata.nsec[1] << 8 | sata.nsec[0];
            sata.left = sata.left ? sata.left : 0x10000;
        } else {
            sata.lba = sata_lba28();
            sata.left = sata.nsec[0] ? sata.nsec[0] : 0x100;
        }
        if (!sata_range()) {
            return;
        }
        switch (c) {
        case 0x42: case 0x40:                   /* READ VERIFY */
            sata_done(0);
            return;
        case 0x25: case 0x35: case 0xc8: case 0xca: case 0x3d:
            sata.dir = 3;
            sata.status = 0x58;
            return;
        case 0x24: case 0x20: case 0x29: case 0xc4:
            memcpy(sata.buf, sata.img + sata.lba * 512, 512);
            sata.n_rd++;
            sata_pio_in();
            return;
        default:
            sata_pio_out();
            return;
        }
    case 0xb0:                                  /* SMART */
        switch (sata.feat[0]) {
        case 0xd0:
            sata_smart_data();
            sata_pio_in();
            sata.left = 0;
            return;
        case 0xd1: case 0xd5:
            memset(sata.buf, 0, 512);
            sata_pio_in();
            sata.left = 0;
            return;
        default:                                /* enable, status: all is well */
            sata.lbam[0] = 0x4f;
            sata.lbah[0] = 0xc2;
            sata_done(0);
            return;
        }
    case 0x2f:                                  /* READ LOG EXT */
        memset(sata.buf, 0, 512);
        sata_pio_in();
        sata.left = 0;
        return;
    case 0xf1: case 0xf2: case 0xf4: case 0xf6: /* security, with a password */
        if (sata.sec_frozen ||
            ((c == 0xf1 || c == 0xf6) && sata.sec_locked) ||
            (c == 0xf2 && (!sata.sec_on || !sata.sec_tries)) ||
            (c == 0xf4 && (!prep || (sata.sec_on && !sata.sec_tries)))) {
            sata_done(0x04);
            return;
        }
        sata_pio_out();
        sata.left = 0;
        return;
    case 0xf3:                                  /* SECURITY ERASE PREPARE */
        if (sata.sec_frozen) {
            sata_done(0x04);
            return;
        }
        sata.sec_prep = true;
        sata_done(0);
        return;
    case 0xf5:                                  /* SECURITY FREEZE LOCK */
        if (sata.sec_locked) {
            sata_done(0x04);
            return;
        }
        sata.sec_frozen = true;
        sata_done(0);
        return;
    case 0xc6:                                  /* SET MULTIPLE MODE */
        if (sata.nsec[0] > 1) {
            sata_done(0x04);                    /* word 47: one sector */
            return;
        }
        sata.mult = sata.nsec[0];
        sata_done(0);
        return;
    case 0xe5:                                  /* CHECK POWER MODE: active */
        sata.nsec[0] = 0xff;
        sata_done(0);
        return;
    case 0xfc:                                  /* the maker's own: temperature */
        sata.nsec[0] = 30;
        sata_done(0);
        return;
    case 0x27:                                  /* READ NATIVE MAX ADDRESS EXT */
        sata_set_lba(sata.sectors - 1);
        sata_done(0);
        return;
    case 0xf8: {                                /* READ NATIVE MAX ADDRESS */
        /* 28 bits: the top four in the device register; a larger disk
         * says "all ones", which sends the asker to the EXT command */
        uint32_t max = MIN(sata.sectors - 1, 0x0fffffff);

        sata.lbal[0] = max;
        sata.lbam[0] = max >> 8;
        sata.lbah[0] = max >> 16;
        sata.dev = (sata.dev & 0xf0) | max >> 24;
        sata_done(0);
        return;
    }
    case 0xef: case 0xe7: case 0xea: case 0xe0: case 0xe1: case 0xe2:
    case 0xe3: case 0xe6: case 0x91: case 0x10:
    case 0x00: case 0xb1:
        sata_done(0);
        return;
    case 0x90:                                  /* EXECUTE DEVICE DIAGNOSTIC */
        sata_done(0);
        sata.error = 1;
        return;
    default:
        fprintf(stderr, "sata: command %02x not known\n", c);
        sata_done(0x04);                        /* ABRT */
        return;
    }
}

/* One sector of a PIO transfer is through. */
static void sata_pio_sector(void)
{
    if (sata.dir == 1) {
        if (sata.left > 1) {
            sata.left--;
            sata.lba++;
            memcpy(sata.buf, sata.img + sata.lba * 512, 512);
            sata.n_rd++;
            sata_pio_in();
        } else {
            sata.dir = 0;
            sata.status = 0x50;
        }
        return;
    }
    switch (sata.cmd) {
    case 0xf1: case 0xf2: case 0xf4: case 0xf6:
        sata.dir = 0;
        sata_sec_data();
        return;
    default:
        memcpy(sata.img + sata.lba * 512, sata.buf, 512);
        sata.n_wr++;
        if (sata.left > 1) {
            sata.left--;
            sata.lba++;
            sata.pos = 0;
            sata.st |= 0x10;
            sata_irq();
            return;
        }
    }
    sata_done(0);
}

static void sata_dma(void)
{
    hwaddr t = sata.dtb;
    uint64_t bytes = (uint64_t)sata.left * 512, at = sata.lba * 512;
    bool wr = sata.cmd == 0x35 || sata.cmd == 0xca || sata.cmd == 0x3d;

    /* one transfer for one command, also when the table leads back here */
    sata.dir = 0;
    for (int i = 0; i < 4096 && bytes; i++, t += 8) {
        uint32_t e[2];

        if (ihu_is_io(t, 8)) {
            break;
        }
        physical_memory_read(t, e, 8);
        uint32_t a = le32_to_cpu(e[0]), n = le32_to_cpu(e[1]);
        n = MIN(n, bytes);
        if (ihu_is_io(a & ~1u, n)) {
            break;
        }
        if (wr) {
            physical_memory_read(a & ~1u, sata.img + at, n);
        } else {
            physical_memory_write(a & ~1u, sata.img + at, n);
        }
        at += n;
        bytes -= n;
        if (a & 1) {
            break;
        }
    }
    if (wr) {
        sata.n_wr += sata.left - bytes / 512;
    } else {
        sata.n_rd += sata.left - bytes / 512;
    }
    if (bytes) {
        /* the table ended before the command's sectors did, or it named our
         * own registers: the bus master's error bit (2 of the driver's
         * 0x104) and an aborted command, not a success with part of the data */
        if (sata.log) {
            fprintf(stderr, "sata: table short by %" PRIu64 " bytes\n",
                    bytes);
        }
        sata.st |= 0x04;
        sata_done(0x04);
        return;
    }
    sata.st |= 0x40;                            /* transfer done */
    sata_done(0);
}

static void sata_shift(uint8_t *r, uint8_t v)
{
    r[1] = r[0];
    r[0] = v;
}

static bool sata_reg(hwaddr a)
{
    return a >= SATA_BASE && a < SATA_BASE + 0x2000;
}

static bool sata_read(hwaddr a, uint64_t *r)
{
    bool hob = sata.devctl & 0x80;

    if (!sata_reg(a)) {
        return false;
    }
    *r = 0;
    switch (a - SATA_BASE) {
    case 0x100:
        if (sata.dir == 1 && sata.pos < 512) {
            *r = sata.buf[sata.pos] | sata.buf[sata.pos + 1] << 8;
            sata.pos += 2;
            if (sata.pos == 512) {
                sata_pio_sector();
            }
        }
        break;
    case 0x104: *r = sata.error; break;
    case 0x108: *r = sata.nsec[hob]; break;
    case 0x10c: *r = sata.lbal[hob]; break;
    case 0x110: *r = sata.lbam[hob]; break;
    case 0x114: *r = sata.lbah[hob]; break;
    case 0x118: *r = sata.dev; break;
    case 0x11c:
    case 0x138: *r = sata.img ? sata.status : 0x80; break;
    case 0x180: *r = sata.ctl1; break;
    case 0x184: *r = sata.st; break;
    case 0x188: *r = sata.ien; break;
    case 0x198: *r = sata.dtb; break;
    case 0x1400: *r = sata.img ? 0x113 : 0; break;     /* SStatus: a disk, gen 1 */
    case 0x1408: *r = sata.scon; break;
    }
    return true;
}

static bool sata_write(hwaddr a, uint64_t v)
{
    if (!sata_reg(a)) {
        return false;
    }
    switch (a - SATA_BASE) {
    case 0x100:
        if (sata.dir == 2 && sata.pos < 512) {
            sata.buf[sata.pos] = v;
            sata.buf[sata.pos + 1] = v >> 8;
            sata.pos += 2;
            if (sata.pos == 512) {
                sata_pio_sector();
            }
        }
        break;
    case 0x104: sata_shift(sata.feat, v); break;
    case 0x108: sata_shift(sata.nsec, v); break;
    case 0x10c: sata_shift(sata.lbal, v); break;
    case 0x110: sata_shift(sata.lbam, v); break;
    case 0x114: sata_shift(sata.lbah, v); break;
    case 0x118: sata.dev = v; break;
    case 0x11c: sata_command(v); break;
    case 0x138:
        if ((v & 4) && sata.img) {              /* software reset */
            sata_signature();
        }
        sata.devctl = v;
        break;
    case 0x180:
        sata.ctl1 = v & ~1u;
        if ((v & 1) && sata.dir == 3) {
            sata_dma();
        }
        break;
    case 0x184:
        sata.st &= v;
        sata_irq();
        break;
    case 0x188:
        sata.ien = v;
        sata_irq();
        break;
    case 0x198: sata.dtb = v; break;
    case 0x1408:
        sata.scon = v;
        if ((v & 1) && sata.img) {              /* COMRESET */
            sata_signature();
        }
        break;
    }
    return true;
}

static void sata_exit(void)
{
    if (sata.img) {
        fprintf(stderr, "sata: %" PRIu64 " sectors read, %" PRIu64 " written\n",
                sata.n_rd, sata.n_wr);
    }
}

/*
 * Power-on, for the machine's reset: the controller's registers cleared, its
 * interrupt down, the disk with its signature. A disk with a user password
 * is locked again, a frozen one is free again, and the five tries are back.
 */
static void sata_reset(void)
{
    sata.ctl1 = sata.st = sata.ien = sata.dtb = sata.scon = 0;
    sata.feat[0] = sata.feat[1] = 0;
    sata.devctl = 0;
    sata.cmd = 0;
    sata.pos = 0;
    sata.left = 0;
    sata.lba = 0;
    sata.mult = 0;
    sata.sec_frozen = sata.sec_prep = false;
    sata.sec_tries = 5;
    sata.sec_locked = sata.sec_on;
    sata_signature();                           /* lowers the interrupt too */
}

static void sata_init(void)
{
    const char *f = getenv("IHU_HDD");
    struct stat st;
    int fd;

    sata.log = getenv("IHU_HDDLOG") != NULL;
    sata.ro = getenv("IHU_HDD_RO") != NULL;
    sata.fd = -1;
    sata.status = 0x50;
    sata.sec_rev = 0xfffe;
    sata.sec_tries = 5;
    if (!f || !*f) {
        return;
    }
    fd = open(f, (sata.ro ? O_RDONLY : O_RDWR) | O_BINARY);
    if (fd < 0 || fstat(fd, &st) < 0 || st.st_size < 512 || (st.st_size & 511)) {
        error_report("IHU_HDD: %s must be a file of whole sectors%s", f,
                     sata.ro ? "" : ", and writable");
        exit(1);
    }
    sata.bytes = st.st_size;
    sata.sectors = st.st_size / 512;
    sata.img = ihu_map(fd, st.st_size, sata.ro);
    if (!sata.img) {
#ifdef _WIN32
        error_report("IHU_HDD: cannot map %s (Windows error %lu; it needs as "
                     "much free memory and page file as the disk is large)",
                     f, GetLastError());
#else
        error_report("IHU_HDD: cannot map %s", f);
#endif
        exit(1);
    }
    if (sata.ro) {
        close(fd);
    } else {
        sata.fd = fd;                           /* for sata_erase */
        sata.sec_file = g_strdup_printf("%s.sec", f);
    }
    sata_sec_load();
    sata.sec_locked = sata.sec_on;              /* as after power-on */
    atexit(sata_exit);
}
