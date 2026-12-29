/*
 * ihu_apix.h : the video link chip to the driver display (APIX2, Inova
 * INAP375T) and the SPI it is reached by. Part of ihu_h2.c.
 *
 * The SPI is none of the R-Car's own (no MSIOF, HSPI, QSPI, no GPIO): it is
 * five registers of the board logic on the expansion bus, at 0x18000d00.
 * Read in SYS.dll (image C):
 *   ef3090bc  the set-up: maps d00, d04, d14 (4 bytes each), d20, d30
 *             (2 bytes each), writes 0x00290001 to d00 if it is not there,
 *             reads chip register 0x4a and wants bit 1 of it; only then
 *             "blSpiInit" is 1, and it is kept
 *   ef308da4  one transfer: writes 0x100 to d04; waits while d14 bit 1,
 *             then while d14 bit 0; writes a 16-bit word to d30; waits
 *             while d14 bit 1, then until d14 bit 0; reads d20 (16 bits)
 *             and takes its low byte. Each wait gives up after 300 ms
 *             (three tries) for a read of one byte, 10 ms otherwise
 *   ef309020  a read: word = (reg & 0x7f) << 8. Its other way (never called
 *             in this image): word 0xfe00 | reg, then register 0x71 must
 *             have bit 4, then register 0x24 is the value
 *   ef3071fc  DevIoGetINAP375TStat (ioctl 0xf60000b1): the set-up, then
 *             register 0x50; bit 1 set = locked = answer 1
 * So the driver reads 0x4a and 0x50 and nothing else, and writes nothing to
 * the chip. No other decompiled module names 0x18000dxx.
 *
 * Guesses, none of them needed by the driver's code:
 *   - the names: d00 control (0x290001: on, and a clock divider?), d04
 *     "clear" (0x100 before every word), d14 status (bit 1 busy, bit 0 a
 *     word was received), d20 received word, d30 word to send
 *   - bit 0 of d14 falls with the 0x100 to d04 and with a read of d20; the
 *     driver would be content with either
 *   - a word with bit 15 set is a write of its low byte to the register in
 *     bits 8-14 (from 0xfe00 | reg: register 0x7e takes an address)
 *   - what the bits mean in the chip: 0x4a bit 1 is taken as "the chip is
 *     up", 0x50 bit 1 is the lock by the driver's own text; every other
 *     register reads as what was written, 0 at first
 * A transfer is done at once: no busy time, no interrupt (the driver polls).
 *
 * IHU_APIXLOG=1: every word in out/io.txt.
 */
#define APIX_BASE   0x18000d00u

static struct {
    uint32_t ctl;
    uint16_t rx;
    bool full;                  /* d14 bit 0: a word is in d20 */
    uint8_t reg[0x80];
    bool log;
    uint64_t words;
} apix;

static uint8_t apix_reg_read(uint8_t reg)
{
    switch (reg) {
    case 0x4a:                  /* the set-up wants bit 1 */
        return 0x02;
    case 0x50:                  /* bit 1: the link is locked */
        return 0x02;
    case 0x71:                  /* bit 4: the value asked by 0x7e is in 0x24 */
        return 0x10;
    case 0x24:
        return apix.reg[apix.reg[0x7e] & 0x7f];
    }
    return apix.reg[reg];
}

static void apix_word(uint16_t w)
{
    uint8_t reg = (w >> 8) & 0x7f;

    apix.words++;
    if (w & 0x8000) {
        apix.reg[reg] = w;
        apix.rx = 0;
    } else {
        apix.rx = apix_reg_read(reg);
    }
    apix.full = true;
    if (apix.log) {
        fprintf(stderr, "apix %s %02x %s %02x\n", w & 0x8000 ? "w" : "r", reg,
                w & 0x8000 ? "<-" : "->", w & 0x8000 ? w & 0xff : apix.rx);
    }
}

static bool apix_read(hwaddr a, uint64_t *r)
{
    switch (a) {
    case APIX_BASE + 0x00:
        *r = apix.ctl;
        return true;
    case APIX_BASE + 0x04:
        *r = 0;
        return true;
    case APIX_BASE + 0x14:
        *r = apix.full ? 1 : 0;
        return true;
    case APIX_BASE + 0x20:
        *r = apix.rx;
        apix.full = false;
        return true;
    case APIX_BASE + 0x30:
        *r = 0;
        return true;
    }
    return false;
}

static bool apix_write(hwaddr a, uint64_t v)
{
    switch (a) {
    case APIX_BASE + 0x00:
        apix.ctl = v;
        return true;
    case APIX_BASE + 0x04:
        if (v & 0x100) {
            apix.full = false;
        }
        return true;
    case APIX_BASE + 0x14:
    case APIX_BASE + 0x20:
        return true;
    case APIX_BASE + 0x30:
        apix_word(v);
        return true;
    }
    return false;
}

/* the board logic and the chip as after power-on (the link itself locks at
 * once: there is no display to wait for) */
static void apix_reset(void)
{
    apix.log = getenv("IHU_APIXLOG") != NULL;
    apix.ctl = 0;
    apix.rx = 0;
    apix.full = false;
    memset(apix.reg, 0, sizeof(apix.reg));
}
