/* Minimal malloc: extern declarations only, no SDK includes. */
#ifndef _INLINECC_MALLOC_H
#define _INLINECC_MALLOC_H

void *malloc(unsigned long size);
void *calloc(unsigned long n, unsigned long size);
void *realloc(void *ptr, unsigned long size);
void free(void *ptr);

void *aligned_alloc(unsigned long align, unsigned long size);
int posix_memalign(void **out, unsigned long align, unsigned long size);
void *memalign(unsigned long align, unsigned long size);
void *valloc(unsigned long size);

#endif
