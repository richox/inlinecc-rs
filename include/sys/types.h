/* Minimal <sys/types.h>: the POSIX scalar typedefs. */
#ifndef _INLINECC_SYS_TYPES_H
#define _INLINECC_SYS_TYPES_H

#include <stddef.h>

typedef long long off_t; /* 64-bit on LP64 */
typedef long ssize_t;
typedef int pid_t;
typedef unsigned int useconds_t;
typedef long suseconds_t;
typedef long clock_t;
typedef long time_t;

#if defined(__APPLE__)
typedef int dev_t;
typedef unsigned long long ino_t;
typedef unsigned short nlink_t;
typedef unsigned short mode_t;
typedef unsigned int uid_t;
typedef unsigned int gid_t;
typedef long blkcnt_t;
typedef int blksize_t;
#else
typedef unsigned long dev_t;
typedef unsigned long ino_t;
typedef unsigned long nlink_t;
typedef unsigned int mode_t;
typedef unsigned int uid_t;
typedef unsigned int gid_t;
typedef long blkcnt_t;
typedef long blksize_t;
#endif

struct timespec {
  time_t tv_sec;
  long tv_nsec;
};

#endif
