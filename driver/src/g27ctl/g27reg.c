#include "g27reg.h"
#include "g27ids.h"
#include "g27cfg.h"

#include <stdio.h>
#include <wchar.h>

BOOL g27reg_dll_path(WCHAR *out, DWORD outChars) {
    WCHAR exePath[MAX_PATH];
    DWORD n = GetModuleFileNameW(NULL, exePath, MAX_PATH);
    if (n == 0 || n >= MAX_PATH) {
        return FALSE;
    }
    WCHAR *lastSlash = wcsrchr(exePath, L'\\');
    if (lastSlash) {
        *(lastSlash + 1) = 0;
    } else {
        exePath[0] = 0;
    }
    swprintf(out, outChars, L"%ls%ls", exePath, L"g27ffb.dll");
    return TRUE;
}

static void build_clsid_key_path(WCHAR *out, DWORD outChars) {
    swprintf(out, outChars, L"%ls%ls", REG_CLSID_BASE, G27FFB_CLSID_STR);
}

/* Creates/updates HKCU\Software\Classes\CLSID\{ours}\InProcServer32 to name dllPath. */
static BOOL write_inproc_server(const WCHAR *dllPath) {
    WCHAR clsidKeyPath[256];
    build_clsid_key_path(clsidKeyPath, 256);

    HKEY hClsid;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, clsidKeyPath, 0, NULL, 0, KEY_WRITE, NULL, &hClsid, NULL) != ERROR_SUCCESS) {
        return FALSE;
    }
    {
        static const WCHAR desc[] = L"g27ffb DirectInput effect driver";
        RegSetValueExW(hClsid, NULL, 0, REG_SZ, (const BYTE *)desc, (DWORD)sizeof(desc));
    }

    BOOL ok = FALSE;
    HKEY hInproc;
    if (RegCreateKeyExW(hClsid, L"InProcServer32", 0, NULL, 0, KEY_WRITE, NULL, &hInproc, NULL) == ERROR_SUCCESS) {
        ok = (RegSetValueExW(hInproc, NULL, 0, REG_SZ, (const BYTE *)dllPath,
                             (DWORD)((wcslen(dllPath) + 1) * sizeof(WCHAR))) == ERROR_SUCCESS);
        static const WCHAR threading[] = L"Both";
        RegSetValueExW(hInproc, L"ThreadingModel", 0, REG_SZ, (const BYTE *)threading, (DWORD)sizeof(threading));
        RegCloseKey(hInproc);
    }
    RegCloseKey(hClsid);
    return ok;
}

/* Reads the currently recorded InProcServer32 path. FALSE if there isn't one. */
static BOOL read_inproc_server(WCHAR *out, DWORD outChars) {
    WCHAR clsidKeyPath[256];
    build_clsid_key_path(clsidKeyPath, 256);

    WCHAR keyPath[320];
    swprintf(keyPath, 320, L"%ls\\InProcServer32", clsidKeyPath);

    DWORD size = outChars * sizeof(WCHAR);
    DWORD type = REG_SZ;
    return RegGetValueW(HKEY_CURRENT_USER, keyPath, NULL, RRF_RT_REG_SZ, &type,
                        (BYTE *)out, &size) == ERROR_SUCCESS;
}

/* TRUE if the G27's OEM force-feedback key currently names our driver, i.e. the user
   has opted in to this driver at some point. */
static BOOL oem_key_points_at_us(void) {
    WCHAR clsid[128] = {0};
    DWORD size = sizeof(clsid);
    DWORD type = REG_SZ;
    if (RegGetValueW(HKEY_CURRENT_USER, REG_OEM_C29B_FF, L"CLSID", RRF_RT_REG_SZ, &type,
                     (BYTE *)clsid, &size) != ERROR_SUCCESS) {
        return FALSE;
    }
    return _wcsicmp(clsid, G27FFB_CLSID_STR) == 0;
}

BOOL g27reg_ensure_current(void) {
    /* Only ever repair an opt-in that already exists. */
    if (!oem_key_points_at_us()) {
        return FALSE;
    }

    WCHAR expected[MAX_PATH * 2];
    if (!g27reg_dll_path(expected, MAX_PATH * 2)) {
        return FALSE;
    }
    /* Nothing to point at: leave the registration alone rather than aim it at a file
       that isn't there. This happens if someone runs g27ctl.exe on its own. */
    if (GetFileAttributesW(expected) == INVALID_FILE_ATTRIBUTES) {
        return FALSE;
    }

    WCHAR current[MAX_PATH * 2] = {0};
    if (read_inproc_server(current, MAX_PATH * 2) && _wcsicmp(current, expected) == 0) {
        return FALSE;
    }

    return write_inproc_server(expected);
}

int g27reg_register(void) {
    HKEY hOem;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, REG_OEM_C29B_FF, 0, KEY_READ | KEY_WRITE, &hOem) != ERROR_SUCCESS) {
        wprintf(L"Native G27 OEM registry key is missing. Run 'g27ctl native' first.\n");
        return 5;
    }

    WCHAR dllPath[MAX_PATH * 2];
    if (!g27reg_dll_path(dllPath, MAX_PATH * 2)) {
        RegCloseKey(hOem);
        wprintf(L"Cannot determine this executable's directory.\n");
        return 6;
    }
    DWORD attrs = GetFileAttributesW(dllPath);
    if (attrs == INVALID_FILE_ATTRIBUTES) {
        RegCloseKey(hOem);
        wprintf(L"DLL not found: %ls\n", dllPath);
        return 6;
    }

    WCHAR currentClsid[128] = {0};
    DWORD size = sizeof(currentClsid);
    DWORD type = REG_SZ;
    LONG rc = RegGetValueW(HKEY_CURRENT_USER, REG_OEM_C29B_FF, L"CLSID", RRF_RT_REG_SZ, &type,
                            (BYTE *)currentClsid, &size);

    /* Record what was there before, so unregister can put it back exactly.
       If there was no CLSID value at all we store the empty string as a sentinel:
       unregister then knows to DELETE the value rather than restore one, which is
       what "original state" means for a wheel that never had an FFB driver. */
    if (!g27_cfg_has(L"OrigClsid_C29B")) {
        if (rc == ERROR_SUCCESS) {
            if (_wcsicmp(currentClsid, G27FFB_CLSID_STR) != 0) {
                g27_cfg_set_str(L"OrigClsid_C29B", currentClsid);
            }
        } else {
            g27_cfg_set_str(L"OrigClsid_C29B", L"");
        }
    }

    if (!write_inproc_server(dllPath)) {
        RegCloseKey(hOem);
        wprintf(L"Cannot create the CLSID key.\n");
        return 7;
    }

    RegSetValueExW(hOem, L"CLSID", 0, REG_SZ, (const BYTE *)G27FFB_CLSID_STR,
                   (DWORD)((wcslen(G27FFB_CLSID_STR) + 1) * sizeof(WCHAR)));
    RegCloseKey(hOem);

    wprintf(L"Registered: CLSID=%ls DLL=%ls\n", G27FFB_CLSID_STR, dllPath);
    return 0;
}

int g27reg_unregister(BOOL purge) {
    WCHAR orig[128] = {0};
    if (g27_cfg_get_str(L"OrigClsid_C29B", orig, 128)) {
        HKEY hOem;
        if (RegOpenKeyExW(HKEY_CURRENT_USER, REG_OEM_C29B_FF, 0, KEY_WRITE, &hOem) == ERROR_SUCCESS) {
            if (orig[0] == 0) {
                /* Sentinel: there was no CLSID value before we registered. Remove ours. */
                RegDeleteValueW(hOem, L"CLSID");
            } else {
                RegSetValueExW(hOem, L"CLSID", 0, REG_SZ, (const BYTE *)orig,
                                (DWORD)((wcslen(orig) + 1) * sizeof(WCHAR)));
            }
            RegCloseKey(hOem);
        }
        g27_cfg_delete(L"OrigClsid_C29B");
    }

    WCHAR clsidKeyPath[256];
    build_clsid_key_path(clsidKeyPath, 256);
    RegDeleteTreeW(HKEY_CURRENT_USER, clsidKeyPath);

    if (purge) {
        RegDeleteTreeW(HKEY_CURRENT_USER, REG_TOOL);
    }

    wprintf(L"Unregistered.%ls\n", purge ? L" (g27tool config removed)" : L"");
    return 0;
}
