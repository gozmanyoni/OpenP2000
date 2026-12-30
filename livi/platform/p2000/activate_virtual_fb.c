/* Initialize only QEMU's virtual display; never operate on a physical ARK fb. */
#include <fcntl.h>
#include <linux/fb.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <unistd.h>

int main(void)
{
    char name[80] = {0};
    FILE *file = fopen("/sys/class/graphics/fb0/name", "r");
    if (!file || !fgets(name, sizeof(name), file)) return 1;
    fclose(file);
    if (strncmp(name, "virtio_gpudrmfb", 14) != 0) return 2;
    int fd = open("/dev/fb0", O_RDWR);
    if (fd < 0) return 3;
    struct fb_var_screeninfo var;
    if (ioctl(fd, FBIOGET_VSCREENINFO, &var) < 0) return 4;
    if (var.xres != 1280 || var.yres != 480) return 5;
    var.activate = FB_ACTIVATE_NOW | FB_ACTIVATE_FORCE;
    if (ioctl(fd, FBIOPUT_VSCREENINFO, &var) < 0) return 6;
    if (ioctl(fd, FBIOBLANK, FB_BLANK_UNBLANK) < 0) return 7;
    close(fd);
    puts("OPENP2000_VIRTUAL_FRAMEBUFFER_ACTIVATED");
    return 0;
}
