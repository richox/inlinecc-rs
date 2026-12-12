/* Minimal <unistd.h>: the process/file primitives used by simple
   programs. */
#ifndef _INLINECC_UNISTD_H
#define _INLINECC_UNISTD_H

#include <sys/types.h>

ssize_t read(int fd, void *buf, size_t n);
ssize_t write(int fd, const void *buf, size_t n);
int close(int fd);
int isatty(int fd);
int chown(const char *path, uid_t uid, gid_t gid);

#endif
