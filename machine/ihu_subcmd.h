/*
 * ihu_subcmd.h : what the vehicle-processor stand-in answers. Part of
 * ihu_sub.h. p[0] and p[1] are the command, as NEventWatcher prints them
 * ("C:D801").
 */
static void sub_start_says(void);

/* a message for the unit: command, then the data */
static void sub_reply(unsigned cmd, const uint8_t *d, unsigned n)
{
    static int b2 = -1;
    uint8_t m[1024];

    if (b2 < 0) {
        /*
         * Byte 2: the unit sends 0x44. On its way in only bit 1 (a piece of
         * a longer message) and bits 5 to 7 (1: device 1) are looked at.
         */
        const char *e = getenv("IHU_SUBB2");

        b2 = e ? strtol(e, NULL, 16) : 0x28;
    }
    m[0] = cmd >> 8;
    m[1] = cmd;
    m[2] = b2;
    memcpy(m + 3, d, n);
    sub_send(m, n + 3);
}

/*
 * The car's state as the unit asks for it (subcpu-start.md). Values marked
 * "guess" are not read from the unit's code.
 */
/* on/off, ignition, back light, infotainment mode (1 = on), usage mode
 * (0 to 4 are taken, 4 behaves as driving; 0x0d, the first guess, is
 * ignored by VehicleFunction: notes/subcpu-car-state.md), car mode, EEL,
 * EPL. A message 8585 from the file of IHU_SUBSEND changes it. */
static void sub_odometer_asked(void);
static bool sub_off;       /* the unit has said its last word before power-off */
static uint8_t sub_state[10] = { 1, 1, 1, 1, 4, 0, 0, 0, 0, 0 };

static void sub_command(const uint8_t *p, unsigned n)
{
    unsigned cmd = p[0] << 8 | p[1];
    const uint8_t *state = sub_state;
    static const uint8_t zero[40];

    if (n < 2) {
        return;                 /* one byte is no command; p[1] is not ours */
    }
    switch (cmd) {
    case 0x960f:            /* HMIManager: the unit's state */
        sub_reply(0x968f, state, 10);
        if (!sub.modes_told) {
            sub.modes_told = true;
            sub_reply(0x8585, state, 8);
        }
        break;
    case 0x8504:            /* HMIManager: the car's modes */
        sub_reply(0x8585, state, 8);
        break;
    case 0x8502: {          /* HMIManager: system parameters, 36 bytes */
        uint8_t d[36] = { 2 };      /* hardware id 2, as the unit's log has it */

        sub_reply(0x968a, d, 36);
        sub_start_says();
        break;
    }
    case 0x9614:
        sub_reply(0x9694, zero, 1);
        break;
    /* What programs asked again and again, or waited their time out for
     * (notes/subcpu-repeats.md; the sizes and checks are read, the values
     * are the code's own defaults or a guess). */
    /*
     * The unit's shutdown (notes/shutdown.md). The car orders it with 8185;
     * the unit tells its programs to save, and waits for this one answer
     * before it lets them end. 8106 is its last word: after it the unit
     * drops its power pin (ihu_h2.c, io_write).
     */
    case 0x8103:
        sub_reply(0x8183, zero, 0);
        break;
    case 0x8106:
        sub_off = true;
        break;
    case 0x9704:            /* TEL: the odometer, for a service call */
        sub_odometer_asked();
        break;
    case 0x9609: {          /* Navi: a car value, s16 of 0 to 900; 11 asks */
        static const uint8_t d[2] = { 0xc2, 0x01 };

        sub_reply(0x9689, d, 2);
        break;
    }
    case 0x5302: {          /* HMIManager's camera service; 3 asks, 5 s apart */
        static const uint8_t d[2] = { 4, 0 };

        sub_reply(0x5384, d, 2);
        break;
    }
    case 0x5303: {
        static const uint8_t d[1] = { 1 };

        sub_reply(0x5383, d, 1);
        break;
    }
    case 0x5305:
        sub_reply(0x5385, zero, 1);
        break;
    case 0xd301:            /* Diag: a data record by its number */
        if (n >= 4 && p[3] == 0x57) {
            uint8_t d[2] = { 0x57, 0 };

            sub_reply(0xd382, d, 2);
        } else if (n >= 4 && p[3] == 0x10) {
            uint8_t d[88] = { 0x10 };

            sub_reply(0xd382, d, 88);
        }
        break;
    case 0xb503: {          /* the driver profile: 1 to 0x0d, or the unit
                             * never tells its programs that the settings
                             * are ready (0x0d: the guest, a guess) */
        static const uint8_t profile[1] = { 0x0d };

        sub_reply(0xb583, profile, 1);
        break;
    }
    case 0x9118:
        sub_reply(0x9198, zero, 1);
        break;
    case 0xa406:
        sub_reply(0xa486, zero, 1);
        break;
    case 0x9d03:
        sub_reply(0x9d83, zero, 1);
        break;
    case 0x9d04:
        sub_reply(0x9d84, zero, 1);
        break;
    case 0xff01:            /* AMM: switch the sound to a source (Resona 0x01000001) */
        if (n >= 16 && p[10] == 1 && p[11] == 0 && p[12] == 1 && p[13] == 0) {
            /* 0x01010000: one record; its first bytes name the source that
             * now plays, and AMM goes on only if that is the one it
             * asked for in p[15] (the names: notes/sound-grant.md).
             * A source not in the table is answered as FM, as before. */
            static const uint8_t names[][3] = {
                { 0x00, 0x00 }, { 0x01, 0x01 }, { 0x11, 0x11, 0x01 },
                { 0x13, 0x11, 0x11 }, { 0x16, 0x11, 0x21 },
                { 0x17, 0x11, 0x31 }, { 0x18, 0x11, 0x41 },
                { 0x1b, 0x11, 0x61 }, { 0x19, 0x11, 0x71 },
                { 0x21, 0x12, 0x11 }, { 0x22, 0x12, 0x12 },
                { 0x24, 0x12, 0x21 }, { 0x59, 0x12, 0x31 },
                { 0x53, 0x14, 0x11 }, { 0x5a, 0x14, 0x12 },
                { 0x54, 0x15, 0x11 }, { 0x42, 0x17 }, { 0x51, 0x18 },
                { 0x57, 0x1a }, { 0x55, 0x1b, 0x11 }, { 0x5b, 0x1b, 0x12 },
                { 0x5d, 0x1b, 0x13 }, { 0x56, 0x1c, 0x11 },
                { 0x5c, 0x1c, 0x12 }, { 0x81, 0x1e, 0x11 },
                { 0x82, 0x1e, 0x12 }, { 0x91, 0x20 }, { 0x92, 0x21 },
                { 0xc1, 0x22 }, { 0x86, 0x23 },
            };
            uint8_t d[21] = { 1, 9, 0x24, 0, 0, p[8], p[9], 1, 1, 0, 0,
                              1, 0, 0, 0, 0x11, 0x01, 0, 0, 0, 0 };
            unsigned k;

            for (k = 0; n >= 16 && k < ARRAY_SIZE(names); k++) {
                if (names[k][0] == p[15]) {
                    d[15] = names[k][1];
                    d[16] = names[k][2];
                }
            }

            sub_reply(0xff09, d, 21);
            /*
             * The answer alone only tells the programs that a change is
             * wanted. AMM runs the change (asks TOM, tells QtArbiter, which
             * gives the app the sound) when the vehicle processor then says
             * so itself: function 0x09070001 with the same name, and the kind
             * and flag of the request (notes/sound-grant.md section 7; read,
             * the sender is inferred). Not for kind 4, the unit's start:
             * that one goes its own way and works without.
             */
            if (n >= 18 && p[16] >= 1 && p[16] <= 7 && p[16] != 4 &&
                !getenv("IHU_NOSRC")) {
                uint8_t g[22] = { 1, 9, 0x24, 0, 0, p[8], p[9], 9, 7, 1, 0,
                                  1, 0, 0, 0, d[15], d[16], d[17], 0, 0,
                                  p[16], p[17] };

                sub_reply(0xff09, g, 22);
            }
            if (sub.log) {
                fprintf(stderr, "sub source %02x kind %02x flag %02x\n",
                        p[15], n > 16 ? p[16] : 0, n > 17 ? p[17] : 0);
            }
        }
        break;
    case 0xff02:            /* AMM: where to start the sound */
        if (n >= 14) {
            uint8_t d[15] = { 2, 9, 0x24, 0, 0, p[8], p[9], 2, 1, 0, 0,
                              0, 0, 0, 0x11 };

            sub_reply(0xff09, d, 15);
        }
        break;
    }
}

