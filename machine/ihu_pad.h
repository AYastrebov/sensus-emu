/*
 * An Xbox One S pad (045e:02ea) for the machine's USB, for work on a pad
 * driver in the unit. The unit has none of its own: its dummy driver takes the
 * device (docs/guide.md, "A game pad"). `ihu pad` puts it in:
 *     device_add ihu-pad,id=pad,bus=usb-bus.1            driven by a script
 *     device_add ihu-pad,id=pad,bus=usb-bus.1,evdev=F    follows a pad of this PC (Linux)
 *     qom-set /machine/peripheral/pad report "..."       14 bytes in hex: what follows
 *                                                        the header of an input packet
 * It is a full speed device, so it goes to an OHCI. Its descriptors are the real
 * pad's (PC, lsusb, 2026-12-29); the packets are as Linux's xpad.c has them.
 *
 * Guesses: that it announces itself after the configuration, and that it reports
 * nothing before the power packet (05 20 .. 01 00).
 */
#include "hw/usb/usb.h"
#include "../usb/desc.h"
#include "qemu/main-loop.h"
#ifdef CONFIG_LINUX
#include <linux/input.h>
#include <sys/ioctl.h>
#endif

#define TYPE_IHU_PAD "ihu-pad"
OBJECT_DECLARE_SIMPLE_TYPE(IhuPad, IHU_PAD)
struct IhuPad {
    USBDevice dev;
    USBEndpoint *in;
    char *evdev;
    int fd;
    bool on;
    uint8_t q[32][64]; int qn[32]; unsigned head, tail;
    uint8_t seq, s[14];
};
static const USBDescStrings pad_strings = { [1] = "Microsoft", [2] = "Controller", [3] = "IHU-VIRTUAL-PAD" };
#define PAD_IF(n, alt, ne, ...) { .bInterfaceNumber = n, .bAlternateSetting = alt, .bNumEndpoints = ne, .bInterfaceClass = 255, .bInterfaceSubClass = 71, .bInterfaceProtocol = 208, .eps = (USBDescEndpoint[]) { __VA_ARGS__ } }
#define PAD_EP(a, t, m, i) { .bEndpointAddress = a, .bmAttributes = t, .wMaxPacketSize = m, .bInterval = i }
static const USBDescDevice pad_desc = {
    .bcdUSB = 0x0200, .bDeviceClass = 255, .bDeviceSubClass = 71, .bDeviceProtocol = 208, .bMaxPacketSize0 = 64, .bNumConfigurations = 1,
    .confs = (USBDescConfig[]) { { .bNumInterfaces = 3, .bConfigurationValue = 1, .bmAttributes = 0xa0, .bMaxPower = 250, .nif = 5,
        .ifs = (USBDescIface[]) {
            PAD_IF(0, 0, 2, PAD_EP(0x02, 3, 64, 4), PAD_EP(0x82, 3, 64, 4)),
            PAD_IF(1, 0, 0, { 0 }), PAD_IF(1, 1, 2, PAD_EP(0x03, 1, 228, 1), PAD_EP(0x83, 1, 64, 1)),
            PAD_IF(2, 0, 0, { 0 }), PAD_IF(2, 1, 2, PAD_EP(0x04, 2, 64, 0), PAD_EP(0x84, 2, 64, 0)) } } },
};
static const USBDesc pad_usb = { .id = { .idVendor = 0x045e, .idProduct = 0x02ea, .bcdDevice = 0x0301, .iManufacturer = 1, .iProduct = 2, .iSerialNumber = 3 }, .full = &pad_desc, .str = pad_strings };

static void pad_say(IhuPad *p, uint8_t kind, uint8_t opt, const uint8_t *body, int n)
{
    unsigned t = p->tail % 32;
    if (p->tail - p->head >= 32) { return; }
    p->q[t][0] = kind; p->q[t][1] = opt; p->q[t][2] = ++p->seq ? p->seq : ++p->seq; p->q[t][3] = n;
    memcpy(p->q[t] + 4, body, n); p->qn[t] = n + 4; p->tail++;
    usb_wakeup(p->in, 0);
}
static void pad_report(IhuPad *p) { if (p->on) { pad_say(p, 0x20, 0, p->s, 14); } }
static void pad_reset(USBDevice *d) { IhuPad *p = IHU_PAD(d); p->on = false; p->head = p->tail = 0; }
static void pad_control(USBDevice *d, USBPacket *k, int request, int value, int index, int length, uint8_t *data)
{
    IhuPad *p = IHU_PAD(d);
    int r = usb_desc_handle_control(d, k, request, value, index, length, data);
    if (r < 0) { k->status = USB_RET_STALL; return; }
    if (request == (DeviceOutRequest | USB_REQ_SET_CONFIGURATION)) {
        static const uint8_t who[28] = { 0x7e, 0xed, 0x82, 0, 0, 0, 0, 0, 0x5e, 0x04, 0xea, 0x02 };
        pad_say(p, 0x02, 0x20, who, 28);
    }
}
static void pad_data(USBDevice *d, USBPacket *k)
{
    IhuPad *p = IHU_PAD(d);
    if (k->pid == USB_TOKEN_IN && k->ep->nr == 2) {
        if (p->head == p->tail) { k->status = USB_RET_NAK; return; }
        unsigned h = p->head++ % 32;
        usb_packet_copy(k, p->q[h], MIN(p->qn[h], k->iov.size));
    } else if (k->pid == USB_TOKEN_OUT && k->ep->nr == 2) {
        uint8_t b[64] = { 0 };
        int n = MIN(k->iov.size, sizeof b);
        usb_packet_copy(k, b, n);
        info_report("ihu-pad: told %02x %02x %02x %02x %02x (%d bytes)", b[0], b[1], b[2], b[3], b[4], n);
        if (b[0] == 0x05 && n >= 5 && b[4] == 0) { p->on = true; pad_report(p); }
    } else { k->status = USB_RET_STALL; }
}
#ifdef CONFIG_LINUX
static void pad_put(IhuPad *p, int at, int v) { p->s[at] = v; p->s[at + 1] = v >> 8; }
static void pad_bit(IhuPad *p, int at, int bit, int on) { p->s[at] = (p->s[at] & ~bit) | (on ? bit : 0); }
static void pad_event(void *o)
{
    static const struct { int code, at, bit; } B[] = { { BTN_A, 0, 0x10 }, { BTN_B, 0, 0x20 }, { BTN_X, 0, 0x40 }, { BTN_Y, 0, 0x80 }, { BTN_START, 0, 4 }, { BTN_SELECT, 0, 8 },
        { BTN_TL, 1, 0x10 }, { BTN_TR, 1, 0x20 }, { BTN_THUMBL, 1, 0x40 }, { BTN_THUMBR, 1, 0x80 } };
    IhuPad *p = o;
    struct input_event e;
    ssize_t r;
    while ((r = read(p->fd, &e, sizeof e)) == sizeof e) {
        if (e.type == EV_KEY && e.code == BTN_MODE) { uint8_t g[2] = { e.value != 0, 0x5b }; if (p->on) { pad_say(p, 0x07, 0x30, g, 2); } }
        else if (e.type == EV_KEY) { for (int i = 0; i < ARRAY_SIZE(B); i++) { if (B[i].code == e.code) { pad_bit(p, B[i].at, B[i].bit, e.value); } } }
        else if (e.type == EV_ABS) {
            switch (e.code) {
            case ABS_Z: pad_put(p, 2, e.value); break;
            case ABS_RZ: pad_put(p, 4, e.value); break;
            case ABS_X: pad_put(p, 6, e.value); break;
            case ABS_Y: pad_put(p, 8, ~e.value); break;
            case ABS_RX: pad_put(p, 10, e.value); break;
            case ABS_RY: pad_put(p, 12, ~e.value); break;
            case ABS_HAT0X: pad_bit(p, 1, 4, e.value < 0); pad_bit(p, 1, 8, e.value > 0); break;
            case ABS_HAT0Y: pad_bit(p, 1, 1, e.value < 0); pad_bit(p, 1, 2, e.value > 0); break;
            }
        } else if (e.type == EV_SYN) { pad_report(p); }
    }
    if (r == 0 || (r < 0 && errno != EAGAIN)) { qemu_set_fd_handler(p->fd, NULL, NULL, NULL); close(p->fd); p->fd = -1; warn_report("ihu-pad: the pad of this PC is gone"); }
}
static bool pad_follow(IhuPad *p, Error **errp)
{
    static const uint8_t axes[] = { ABS_Z, ABS_RZ, ABS_X, ABS_Y, ABS_RX, ABS_RY };
    static const uint8_t at[] = { 2, 4, 6, 8, 10, 12 };
    struct input_absinfo a;

    p->fd = open(p->evdev, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (p->fd < 0) { error_setg_errno(errp, errno, "%s", p->evdev); return false; }
    for (int i = 0; i < ARRAY_SIZE(axes); i++) {        /* where the sticks rest now: events tell changes only */
        if (ioctl(p->fd, EVIOCGABS(axes[i]), &a) < 0) {
            error_setg(errp, "%s is no game pad", p->evdev); close(p->fd); p->fd = -1; return false;
        }
        pad_put(p, at[i], axes[i] == ABS_Y || axes[i] == ABS_RY ? ~a.value : a.value);
    }
    qemu_set_fd_handler(p->fd, pad_event, NULL, p);
    return true;
}
#else
static bool pad_follow(IhuPad *p, Error **errp) { error_setg(errp, "evdev is for Linux only"); return false; }
#endif
static void pad_set_report(Object *o, const char *text, Error **errp)
{
    IhuPad *p = IHU_PAD(o);
    for (int i = 0; i < 14; i++) {
        unsigned v; int n;
        if (sscanf(text, " %2x%n", &v, &n) != 1) { error_setg(errp, "14 bytes in hex, please"); return; }
        p->s[i] = v; text += n;
    }
    pad_report(p);
}
static char *pad_get_report(Object *o, Error **errp)
{
    IhuPad *p = IHU_PAD(o);
    GString *g = g_string_new(NULL);
    for (int i = 0; i < 14; i++) { g_string_append_printf(g, "%02x ", p->s[i]); }
    return g_string_free(g, FALSE);
}
static void pad_realize(USBDevice *d, Error **errp)
{
    IhuPad *p = IHU_PAD(d);
    usb_desc_init(d);
    p->in = usb_ep_get(d, USB_TOKEN_IN, 2);
    p->fd = -1;
    if (p->evdev && *p->evdev) { pad_follow(p, errp); }
}
static void pad_unrealize(USBDevice *d) { IhuPad *p = IHU_PAD(d); if (p->fd >= 0) { qemu_set_fd_handler(p->fd, NULL, NULL, NULL); close(p->fd); } }
static const Property pad_props[] = { DEFINE_PROP_STRING("evdev", IhuPad, evdev) };
static void pad_class(ObjectClass *c, const void *data)
{
    USBDeviceClass *u = USB_DEVICE_CLASS(c);
    u->product_desc = "Xbox One S pad"; u->usb_desc = &pad_usb;
    u->realize = pad_realize; u->unrealize = pad_unrealize; u->handle_reset = pad_reset; u->handle_control = pad_control; u->handle_data = pad_data;
    device_class_set_props(DEVICE_CLASS(c), pad_props);
    object_class_property_add_str(c, "report", pad_get_report, pad_set_report);
}
static const TypeInfo pad_type = { .name = TYPE_IHU_PAD, .parent = TYPE_USB_DEVICE, .instance_size = sizeof(IhuPad), .class_init = pad_class };
static void pad_register(void) { type_register_static(&pad_type); }
type_init(pad_register)
