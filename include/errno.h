/* Minimal errno: `errno` is a macro over the libc accessor on both
   platforms (a bare `errno` symbol does not exist in either). Values for
   the common cases match POSIX; the few that differ are branched. */
#ifndef _INLINECC_ERRNO_H
#define _INLINECC_ERRNO_H

#if defined(__APPLE__)
extern int *__error(void);
#define errno (*__error())
#else
extern int *__errno_location(void);
#define errno (*__errno_location())
#endif

#define EPERM 1
#define ENOENT 2
#define ESRCH 3
#define EINTR 4
#define EIO 5
#define ENXIO 6
#define E2BIG 7
#define ENOEXEC 8
#define EBADF 9
#define ECHILD 10
#define EAGAIN 11
#define ENOMEM 12
#define EACCES 13
#define EFAULT 14
#define EBUSY 16
#define EEXIST 17
#define EXDEV 18
#define ENODEV 19
#define ENOTDIR 20
#define EISDIR 21
#define EINVAL 22
#define ENFILE 23
#define EMFILE 24
#define ENOTTY 25
#define EFBIG 27
#define ENOSPC 28
#define ESPIPE 29
#define EROFS 30
#define EMLINK 31
#define EPIPE 32
#define EDOM 33
#define ERANGE 34
#define EDEADLK 35
#define ENOSYS 78
#define ENOTEMPTY 90
#define EILSEQ 92
#define EOPNOTSUPP 45

#define EWOULDBLOCK EAGAIN
#define ENOTSUP EOPNOTSUPP

#if defined(__APPLE__)
#define ENAMETOOLONG 63
#define ENOLCK 77
#define EOVERFLOW 84
#else
#define ENAMETOOLONG 36
#define ENOLCK 37
#define EOVERFLOW 75
#endif

#endif
