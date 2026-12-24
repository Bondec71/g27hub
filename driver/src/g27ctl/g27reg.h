#ifndef G27REG_H
#define G27REG_H

#include <windows.h>

/* Returns 0 on success, or an error code (see the messages printed). */
int g27reg_register(void);
int g27reg_unregister(BOOL purge);

/* Where the FFB DLL is expected to live: next to the running executable. This is the
   path 'register' records. */
BOOL g27reg_dll_path(WCHAR *out, DWORD outChars);

/* Keeps an existing registration pointing at the DLL next to this executable.
 *
 * COM requires InProcServer32 to hold an absolute path, so moving or renaming the
 * project directory would otherwise silently break force feedback in every game while
 * the registry still looked correct. Rather than making that a rule the user has to
 * know, the commands people run routinely call this and it repairs itself.
 *
 * Deliberately does NOT register anything that is not already registered: if the user
 * never ran 'register', that stays true. Returns TRUE only if it actually changed the
 * recorded path, so the caller can mention it. */
BOOL g27reg_ensure_current(void);

#endif /* G27REG_H */
