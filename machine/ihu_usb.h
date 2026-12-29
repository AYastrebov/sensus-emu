/*
 * The three USB hosts of the R-Car H2, each an EHCI and an OHCI controller
 * behind a small bridge of the chip ("AHB-PCI"), as the unit's start code
 * sets them up (PC, 2026-12-28, its register log; the same for all three):
 *
 *   bridge     its window    OHCI          EHCI          interrupt
 *   ee090000   ee080000      ee080000      ee081000      SPI 108
 *   ee0b0000   ee0a0000      ee0a0000      ee0a1000      SPI 112
 *   ee0d0000   ee0c0000      ee0c0000      ee0c1000      SPI 113
 *
 * The addresses are also in the unit's registry (RegBase of the classes OHCI,
 * EHCI, OHCI1, ...). The two controllers of a host share one interrupt line,
 * and the unit's kernel tells them apart by the bridge's status register
 * (read, nk.exe 800127dc and the two after it): bridge + 0x824, bit 17 the
 * EHCI, bit 16 the OHCI; neither set, it takes the interrupt for nobody's and
 * returns, with the line still up. So that register is answered here. The
 * kernel masks and unmasks both of a host by the one line (interrupts 0x8c,
 * 0x90, 0x91 of the chip, which are these SPI numbers; read, nk.exe).
 *
 * The controllers themselves are QEMU's own (platform-ehci-usb, sysbus-ohci);
 * the bridge's registers stay in the machine's register store, where the
 * start code writes them and reads them back, which is all it does with them.
 * A stick is QEMU's usb-storage on one of the EHCI buses:
 *     -drive if=none,id=stick,file=F,format=raw -device usb-storage,drive=stick,bus=usb-bus.0
 * The buses in the order they are made here: usb-bus.0 EHCI of host 0,
 * usb-bus.1 its OHCI, usb-bus.2 EHCI of host 1, and so on.
 *
 * Guesses: that an EHCI of six ports (QEMU's) is taken where the chip has one;
 * that nothing of the port power and over-current pins is needed.
 */
#include "hw/usb/hcd-ehci.h"
#include "hw/usb/hcd-ohci.h"

static const struct { hwaddr base; int spi; } usb_host[3] = {
    { 0xee080000, 108 }, { 0xee0a0000, 112 }, { 0xee0c0000, 113 },
};
/* per host: bit 0 the OHCI's line, bit 1 the EHCI's */
static uint8_t usb_lines[3];

static void usb_line(void *opaque, int n, int level)
{
    int i = n / 2;

    usb_lines[i] = (usb_lines[i] & ~(1 << (n & 1))) | (!!level << (n & 1));
    qemu_set_irq(ihu.spi[usb_host[i].spi], usb_lines[i] != 0);
}

/* the bridge's interrupt status: who of the two it is */
static bool usb_read(hwaddr a, uint64_t *r)
{
    int i;

    for (i = 0; i < 3; i++) {
        if (a == usb_host[i].base + 0x10824) {
            *r = (uint64_t)usb_lines[i] << 16;
            return true;
        }
    }
    return false;
}

static void usb_init(void)
{
    qemu_irq *in = qemu_allocate_irqs(usb_line, NULL, 6);
    int i;

    if (getenv("IHU_USB") && !strcmp(getenv("IHU_USB"), "off")) {
        return;                 /* as before: nothing there, for comparison */
    }
    /* for finding faults: IHU_USB=1 or 2 hosts only, IHU_USB_OHCI=off none of those */
    for (i = 0; i < (getenv("IHU_USB") ? MIN(3, atoi(getenv("IHU_USB"))) : 3); i++) {
        DeviceState *ehci = qdev_new(TYPE_PLATFORM_EHCI);
        DeviceState *ohci = qdev_new(TYPE_SYSBUS_OHCI);

        sysbus_realize_and_unref(SYS_BUS_DEVICE(ehci), &error_fatal);
        sysbus_mmio_map(SYS_BUS_DEVICE(ehci), 0, usb_host[i].base + 0x1000);
        sysbus_connect_irq(SYS_BUS_DEVICE(ehci), 0, in[i * 2 + 1]);

        if (getenv("IHU_USB_OHCI")) {
            continue;
        }
        qdev_prop_set_uint32(ohci, "num-ports", 1);
        sysbus_realize_and_unref(SYS_BUS_DEVICE(ohci), &error_fatal);
        sysbus_mmio_map(SYS_BUS_DEVICE(ohci), 0, usb_host[i].base);
        sysbus_connect_irq(SYS_BUS_DEVICE(ohci), 0, in[i * 2]);
    }
}
