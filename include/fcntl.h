/* Minimal <fcntl.h>: open(2) and the open flags. Values match the host
   libc's, because they travel straight into open(2). */
#ifndef _INLINECC_FCNTL_H
#define _INLINECC_FCNTL_H

#include <sys/types.h>

#define O_RDONLY 0
#define O_WRONLY 1
#define O_RDWR 2

#if defined(__APPLE__)
#define O_APPEND 0x0008
#define O_CREAT 0x0200
#define O_TRUNC 0x0400
#define O_EXCL 0x0800
#else
#define O_CREAT 0100
#define O_EXCL 0200
#define O_TRUNC 01000
#define O_APPEND 02000
#endif

int open(const char *path, int flags, ...);

#endif
