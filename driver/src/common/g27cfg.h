#ifndef G27CFG_H
#define G27CFG_H

#include <windows.h>

/* Reads/writes DWORD values under HKCU\Software\g27tool. */
DWORD g27_cfg_get(const WCHAR *name, DWORD def);
BOOL  g27_cfg_set(const WCHAR *name, DWORD v);

/* Reads/writes strings (used for OrigClsid_C29B). */
BOOL g27_cfg_get_str(const WCHAR *name, WCHAR *out, DWORD outChars);
BOOL g27_cfg_set_str(const WCHAR *name, const WCHAR *v);
BOOL g27_cfg_has(const WCHAR *name);
BOOL g27_cfg_delete(const WCHAR *name);

#endif /* G27CFG_H */
