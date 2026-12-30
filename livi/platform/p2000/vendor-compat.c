/* Application-local compatibility with the pinned ARM glibc 2.27.
 * The original Linaro headers and __fxstatat64 agree on _STAT_VER_LINUX=3.
 * No system library or vendor binary is changed.
 */
extern int __xstat64(int, const char *, void *);
extern int __fxstat64(int, int, void *);

/* The Cortex-A5 exposes the Linux ARM userspace TLS pointer in TPIDRURO.
 * Compiling for that CPU makes this a direct mrc, without a recursive helper.
 */
void *__aeabi_read_tp(void)
{
    return __builtin_thread_pointer();
}

int stat64(const char *path, void *buffer)
{
    return __xstat64(3, path, buffer);
}

int fstat64(int fd, void *buffer)
{
    return __fxstat64(3, fd, buffer);
}
