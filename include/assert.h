/* Minimal assert: self-contained so header order does not matter.
   The failure message goes to stdout; linking it to stderr would drag in
   the platform's stream-symbol quirks. */
#ifndef _INLINECC_ASSERT_H
#define _INLINECC_ASSERT_H

#ifdef NDEBUG

#define assert(x) ((void)0)

#else

int printf(const char *fmt, ...);
_Noreturn void abort(void);

#define assert(x)                                                              \
  ((x) ? (void)0                                                               \
       : (printf("Assertion failed: %s, %s:%d\n", #x, __FILE__, __LINE__),     \
          abort()))

#endif

#endif
