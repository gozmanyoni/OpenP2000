#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <unistd.h>

/* The retained Linaro/syscall time32 ABI, independent of build-host headers. */
struct legacy_stat64 {
    uint64_t dev;
    uint32_t pad1, old_ino, mode, nlink, uid, gid;
    uint64_t rdev;
    uint32_t pad2;
    int64_t size;
    int32_t blksize;
    int64_t blocks;
    int32_t atime; uint32_t atime_ns;
    int32_t mtime; uint32_t mtime_ns;
    int32_t ctime; uint32_t ctime_ns;
    uint64_t ino;
};
_Static_assert(sizeof(struct legacy_stat64) == 104, "old ARM stat64 ABI");
_Static_assert(offsetof(struct legacy_stat64, mode) == 16, "mode ABI");
_Static_assert(offsetof(struct legacy_stat64, size) == 48, "size ABI");
_Static_assert(offsetof(struct legacy_stat64, ino) == 96, "inode ABI");
extern int stat64(const char *, struct legacy_stat64 *);
extern int fstat64(int, struct legacy_stat64 *);

extern void *__aeabi_read_tp(void);
static void *worker_tp;

static void *worker(void *unused)
{
    (void)unused;
    worker_tp = __aeabi_read_tp();
    errno = ENOENT;
    return errno == ENOENT ? NULL : (void *)(uintptr_t)1;
}

int main(int argc, char **argv)
{
    if (argc != 2) return 2;
    struct legacy_stat64 a, b;
    if (stat64(argv[1], &a) != 0) return 3;
    int fd = open(argv[1], O_RDONLY);
    if (fd < 0 || fstat64(fd, &b) != 0) return 4;
    close(fd);
    if ((a.mode & 0170000) != 0100000 || a.size != 438124 ||
        a.size != b.size || a.ino != b.ino) return 5;
    void *main_tp = __aeabi_read_tp();
    errno = EBADF;
    pthread_t thread;
    void *result = (void *)(uintptr_t)1;
    if (pthread_create(&thread, NULL, worker, NULL) != 0) return 6;
    if (pthread_join(thread, &result) != 0 || result != NULL) return 7;
    if (!main_tp || !worker_tp || main_tp == worker_tp || errno != EBADF) return 8;
    puts("{\"stat64_size\":104,\"file_bytes\":438124,\"stat_fstat_match\":true,\"thread_local_storage\":true}");
    return 0;
}
