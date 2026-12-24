#ifndef G27LOG_H
#define G27LOG_H

/* level: 1 = info, 2 = verbose (mixer). Writes only if level <= the configured Log value. */
void g27_log(int level, const char *fmt, ...);

#endif /* G27LOG_H */
