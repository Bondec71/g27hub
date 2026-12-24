#include <windows.h>
#include <shellapi.h>
#include <stdio.h>
#include <wchar.h>
#include <stdlib.h>

#include "g27hid.h"
#include "g27cfg.h"
#include "g27ids.h"
#include "g27reg.h"

static void print_status(void) {
    /* Repair a registration left pointing at an old location before reporting it, so
       status never shows a problem the tool could simply have fixed. */
    if (g27reg_ensure_current()) {
        wprintf(L"Note: the registered DLL path was stale (the project directory moved);\n"
                L"      it now points at this build. Nothing else to do.\n");
    }

    G27Device devs[8];
    int n = g27_find(devs, 8);

    if (n == 0) {
        wprintf(L"No G27 found.\n");
    }
    for (int i = 0; i < n; i++) {
        const WCHAR *mode = (devs[i].pid == G27_PID_NATIVE) ? L"native" : L"compatibility";
        HANDLE h = g27_open(devs[i].path, FALSE);
        USHORT outLen = 0;
        if (h != INVALID_HANDLE_VALUE) {
            USHORT inLen = 0;
            g27_caps(h, &inLen, &outLen);
            CloseHandle(h);
        }
        wprintf(L"G27: pid=%04X mode=%ls version=%04X outLen=%u path=%ls\n",
                devs[i].pid, mode, devs[i].version, outLen, devs[i].path);
    }

    HKEY hKey;
    BOOL registrato = FALSE;
    WCHAR oemClsid[128] = {0};
    if (RegOpenKeyExW(HKEY_CURRENT_USER, REG_OEM_C29B_FF, 0, KEY_READ, &hKey) == ERROR_SUCCESS) {
        DWORD size = sizeof(oemClsid);
        DWORD type = REG_SZ;
        if (RegGetValueW(HKEY_CURRENT_USER, REG_OEM_C29B_FF, L"CLSID", RRF_RT_REG_SZ, &type,
                          (BYTE *)oemClsid, &size) == ERROR_SUCCESS) {
            if (_wcsicmp(oemClsid, G27FFB_CLSID_STR) == 0) {
                registrato = TRUE;
            }
        }
        RegCloseKey(hKey);
    }
    wprintf(L"FFB registration: %ls\n", registrato ? L"registered" : L"not registered");
    wprintf(L"  driver CLSID:   %ls\n", G27FFB_CLSID_STR);
    wprintf(L"  OEM key CLSID:  %ls\n", oemClsid[0] ? oemClsid : L"(not set)");

    /* The CLSID matching is not enough to conclude anything works: the COM registration
       records an absolute path to the DLL, so moving or renaming the project directory
       leaves a registration that looks perfect and fails at load time with a bare
       "module not found". Check the path on disk, and check it is the DLL sitting next
       to this executable rather than a stale copy somewhere else. */
    WCHAR regDll[MAX_PATH * 2] = {0};
    DWORD dllSize = sizeof(regDll);
    DWORD dllType = REG_SZ;
    WCHAR clsidKey[256];
    swprintf(clsidKey, 256, L"%ls%ls\\InProcServer32", REG_CLSID_BASE, G27FFB_CLSID_STR);
    if (RegGetValueW(HKEY_CURRENT_USER, clsidKey, NULL, RRF_RT_REG_SZ, &dllType,
                     (BYTE *)regDll, &dllSize) == ERROR_SUCCESS) {
        BOOL exists = (GetFileAttributesW(regDll) != INVALID_FILE_ATTRIBUTES);
        wprintf(L"  registered DLL: %ls%ls\n", regDll, exists ? L"" : L"   <-- MISSING");
    } else if (registrato) {
        wprintf(L"  registered DLL: (no InProcServer32 key)\n");
    }

    DWORD logv = g27_cfg_get(L"Log", 0);
    DWORD invertv = g27_cfg_get(L"Invert", 0);
    DWORD gainv = g27_cfg_get(L"MasterGain", 100);
    wprintf(L"Log=%u Invert=%u MasterGain=%u\n", logv, invertv, gainv);

    DWORD hvci = 0xFFFFFFFF;
    DWORD size = sizeof(hvci);
    DWORD type = REG_DWORD;
    LONG rc = RegGetValueW(HKEY_LOCAL_MACHINE,
        L"SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity",
        L"Enabled", RRF_RT_REG_DWORD, &type, (BYTE *)&hvci, &size);
    if (rc == ERROR_SUCCESS) {
        wprintf(L"Memory Integrity (HVCI) Enabled=%u\n", hvci);
    } else {
        wprintf(L"Memory Integrity (HVCI): not readable\n");
    }
}

static int find_valid_compat(G27Device *out) {
    G27Device devs[8];
    int n = g27_find(devs, 8);
    for (int i = 0; i < n; i++) {
        if (devs[i].pid == G27_PID_COMPAT) {
            *out = devs[i];
            return 1;
        }
    }
    return 0;
}

static int find_native(G27Device *out) {
    G27Device devs[8];
    int n = g27_find(devs, 8);
    for (int i = 0; i < n; i++) {
        if (devs[i].pid == G27_PID_NATIVE) {
            *out = devs[i];
            return 1;
        }
    }
    return 0;
}

static void build_range_cmd(unsigned range, BYTE cmd[7]) {
    cmd[0] = 0xF8;
    cmd[1] = 0x81;
    cmd[2] = (BYTE)(range & 0xFF);
    cmd[3] = (BYTE)((range >> 8) & 0xFF);
    cmd[4] = 0x00;
    cmd[5] = 0x00;
    cmd[6] = 0x00;
}

static int cmd_native(unsigned range) {
    G27Device dev;

    if (range < G27_RANGE_MIN || range > G27_RANGE_MAX) {
        wprintf(L"Invalid range: must be %u..%u.\n", G27_RANGE_MIN, G27_RANGE_MAX);
        return 1;
    }

    /* This is the command people run every session (it is what g27-native.cmd does), so
       it is the natural place to keep the COM registration pointing at the current build.
       Moving or renaming the project directory therefore needs no action from anyone. */
    if (g27reg_ensure_current()) {
        wprintf(L"Note: updated the registered DLL path to this location.\n");
    }

    if (!find_native(&dev)) {
        if (!find_valid_compat(&dev)) {
            wprintf(L"G27 not found: is it connected and powered on?\n");
            return 2;
        }

        HANDLE h = g27_open(dev.path, FALSE);
        if (h == INVALID_HANDLE_VALUE) {
            wprintf(L"Cannot open the device: error %lu\n", GetLastError());
            return 3;
        }
        if (!g27_send(h, CMD_REVERT_ON_RESET)) {
            DWORD err = GetLastError();
            CloseHandle(h);
            wprintf(L"Sending CMD_REVERT_ON_RESET failed: error %lu\n", err);
            return 3;
        }
        Sleep(20);
        g27_send(h, CMD_SWITCH_G27); /* result deliberately ignored */
        CloseHandle(h);

        int found = 0;
        for (int i = 0; i < 40 && !found; i++) {
            Sleep(250);
            G27Device tmp;
            if (find_native(&tmp)) {
                dev = tmp;
                found = 1;
            }
        }
        if (!found) {
            wprintf(L"The G27 did not reappear in native mode within 10s.\n");
            return 4;
        }
    }

    Sleep(500);
    if (!find_native(&dev)) {
        wprintf(L"The native G27 is no longer present.\n");
        return 4;
    }
    HANDLE h = g27_open(dev.path, FALSE);
    if (h == INVALID_HANDLE_VALUE) {
        wprintf(L"Cannot open the native device: error %lu\n", GetLastError());
        return 3;
    }
    BYTE cmd[7];
    build_range_cmd(range, cmd);
    g27_send(h, cmd);
    CloseHandle(h);

    wprintf(L"G27 in native mode, range %u\xB0\n", range);
    return 0;
}

static int cmd_range(unsigned range) {
    if (range < G27_RANGE_MIN || range > G27_RANGE_MAX) {
        wprintf(L"Invalid range: must be %u..%u.\n", G27_RANGE_MIN, G27_RANGE_MAX);
        return 1;
    }
    G27Device dev;
    if (!find_native(&dev)) {
        wprintf(L"The G27 is not in native mode. Run 'g27ctl native' first.\n");
        return 2;
    }
    HANDLE h = g27_open(dev.path, FALSE);
    if (h == INVALID_HANDLE_VALUE) {
        wprintf(L"Cannot open the device: error %lu\n", GetLastError());
        return 3;
    }
    BYTE cmd[7];
    build_range_cmd(range, cmd);
    BOOL ok = g27_send(h, cmd);
    CloseHandle(h);
    if (!ok) {
        wprintf(L"Sending the range command failed.\n");
        return 3;
    }
    wprintf(L"Range set to %u\xB0\n", range);
    return 0;
}

static int cmd_autocenter(const WCHAR *arg) {
    G27Device dev;
    if (!find_native(&dev)) {
        wprintf(L"The G27 is not in native mode. Run 'g27ctl native' first.\n");
        return 2;
    }
    HANDLE h = g27_open(dev.path, FALSE);
    if (h == INVALID_HANDLE_VALUE) {
        wprintf(L"Cannot open the device: error %lu\n", GetLastError());
        return 3;
    }

    if (_wcsicmp(arg, L"off") == 0) {
        BOOL ok = g27_send(h, CMD_AUTOCENTER_OFF);
        CloseHandle(h);
        if (!ok) {
            wprintf(L"Sending the auto-center off command failed.\n");
            return 3;
        }
        wprintf(L"Auto-center disabled.\n");
        return 0;
    }

    unsigned pct = (unsigned)_wtoi(arg);
    if (pct > 100) {
        CloseHandle(h);
        wprintf(L"Invalid percentage: must be 0..100.\n");
        return 1;
    }

    BOOL ok = g27_autocenter_apply(h, pct);
    CloseHandle(h);
    if (!ok) {
        wprintf(L"Sending the auto-center command failed.\n");
        return 3;
    }

    BYTE coeff = 0, clip = 0;
    if (g27_autocenter_fields(pct, &coeff, &clip)) {
        wprintf(L"Auto-center set to %u%% (coeff=%u clip=%u)\n", pct, coeff, clip);
    } else {
        wprintf(L"Auto-center disabled.\n");
    }
    return 0;
}

/* Diagnostic: send the two spring fields verbatim, bypassing the percentage curve.
   Useful for finding the usable range on a different wheel, or for re-tuning the
   curve in g27hid.c against what the hardware actually does. */
static int cmd_autocenter_raw(const WCHAR *coeffArg, const WCHAR *clipArg) {
    int coeff = _wtoi(coeffArg);
    int clip = _wtoi(clipArg);
    if (coeff < 0 || coeff > 255 || clip < 0 || clip > 255) {
        wprintf(L"Invalid values: coeff and clip must both be 0..255.\n");
        return 1;
    }
    if ((unsigned)coeff > G27_AC_COEFF_MAX) {
        wprintf(L"Note: coeff above %u is outside the documented 0..%u range.\n",
                G27_AC_COEFF_MAX, G27_AC_COEFF_MAX);
    }

    G27Device dev;
    if (!find_native(&dev)) {
        wprintf(L"The G27 is not in native mode. Run 'g27ctl native' first.\n");
        return 2;
    }
    HANDLE h = g27_open(dev.path, FALSE);
    if (h == INVALID_HANDLE_VALUE) {
        wprintf(L"Cannot open the device: error %lu\n", GetLastError());
        return 3;
    }

    BOOL ok = g27_autocenter_apply_raw(h, (BYTE)coeff, (BYTE)clip);
    CloseHandle(h);
    if (!ok) {
        wprintf(L"Sending the auto-center command failed.\n");
        return 3;
    }
    wprintf(L"Auto-center set raw: coeff=%d clip=%d\n", coeff, clip);
    return 0;
}

static int cmd_test_ffb(void) {
    G27Device dev;
    if (!find_native(&dev)) {
        wprintf(L"The G27 is not in native mode. Run 'g27ctl native' first.\n");
        return 2;
    }
    HANDLE h = g27_open(dev.path, FALSE);
    if (h == INVALID_HANDLE_VALUE) {
        wprintf(L"Cannot open the device: error %lu\n", GetLastError());
        return 3;
    }

    static const BYTE FORCE_A[7] = {0x11, 0x08, 0xC0, 0x80, 0x00, 0x00, 0x00};
    static const BYTE FORCE_B[7] = {0x11, 0x08, 0x40, 0x80, 0x00, 0x00, 0x00};

    g27_send(h, CMD_AUTOCENTER_OFF);

    wprintf(L"Force A in 3 seconds (lasts 1.5s)...\n");
    fflush(stdout);
    Sleep(3000);
    wprintf(L">>> NOW: FORCE A <<<\n");
    fflush(stdout);
    g27_send(h, FORCE_A);
    Sleep(1500);
    g27_send(h, CMD_STOP);
    wprintf(L"(end of force A)\n");
    fflush(stdout);

    Sleep(1500);
    wprintf(L">>> NOW: FORCE B <<<\n");
    fflush(stdout);
    g27_send(h, FORCE_B);
    Sleep(1500);
    g27_send(h, CMD_STOP);
    wprintf(L"(end of force B)\n");
    fflush(stdout);

    g27_autocenter_apply(h, 40);

    CloseHandle(h);
    wprintf(L"test-ffb done.\n");
    return 0;
}

int main(void) {
    int argc = 0;
    LPWSTR *argv = CommandLineToArgvW(GetCommandLineW(), &argc);
    if (!argv || argc < 2) {
        wprintf(L"Usage: g27ctl status|native [--range N]|range N|autocenter P|off|test-ffb|\n"
                L"             register|unregister [--purge]|log 0|1|2|invert on|off|gain 0..100|list\n"
                L"       g27ctl autocenter-raw COEFF CLIP   (diagnostic)\n");
        if (argv) LocalFree(argv);
        return 0;
    }

    int rc = 0;

    if (wcscmp(argv[1], L"list") == 0) {
        G27Device devs[8];
        int n = g27_find(devs, 8);
        for (int i = 0; i < n; i++) {
            wprintf(L"pid=%04X version=%04X path=%ls\n", devs[i].pid, devs[i].version, devs[i].path);
        }
    } else if (wcscmp(argv[1], L"status") == 0) {
        print_status();
    } else if (wcscmp(argv[1], L"native") == 0) {
        unsigned range = 900;
        for (int i = 2; i < argc - 1; i++) {
            if (wcscmp(argv[i], L"--range") == 0) {
                range = (unsigned)_wtoi(argv[i + 1]);
            }
        }
        rc = cmd_native(range);
    } else if (wcscmp(argv[1], L"range") == 0) {
        if (argc < 3) {
            wprintf(L"Usage: g27ctl range N\n");
            rc = 1;
        } else {
            rc = cmd_range((unsigned)_wtoi(argv[2]));
        }
    } else if (wcscmp(argv[1], L"test-ffb") == 0) {
        rc = cmd_test_ffb();
    } else if (wcscmp(argv[1], L"autocenter") == 0) {
        if (argc < 3) {
            wprintf(L"Usage: g27ctl autocenter P|off\n");
            rc = 1;
        } else {
            rc = cmd_autocenter(argv[2]);
        }
    } else if (wcscmp(argv[1], L"autocenter-raw") == 0) {
        if (argc < 4) {
            wprintf(L"Usage: g27ctl autocenter-raw COEFF CLIP   (diagnostic; 0..%u / 0..255)\n",
                    G27_AC_COEFF_MAX);
            rc = 1;
        } else {
            rc = cmd_autocenter_raw(argv[2], argv[3]);
        }
    } else if (wcscmp(argv[1], L"register") == 0) {
        rc = g27reg_register();
    } else if (wcscmp(argv[1], L"unregister") == 0) {
        BOOL purge = (argc >= 3 && wcscmp(argv[2], L"--purge") == 0);
        rc = g27reg_unregister(purge);
    } else if (wcscmp(argv[1], L"log") == 0) {
        if (argc < 3) {
            wprintf(L"Usage: g27ctl log 0|1|2\n");
            rc = 1;
        } else {
            DWORD v = (DWORD)_wtoi(argv[2]);
            if (v > 2) {
                wprintf(L"Invalid value: must be 0, 1 or 2.\n");
                rc = 1;
            } else {
                g27_cfg_set(L"Log", v);
                wprintf(L"Log set to %u\n", v);
            }
        }
    } else if (wcscmp(argv[1], L"invert") == 0) {
        if (argc < 3) {
            wprintf(L"Usage: g27ctl invert on|off\n");
            rc = 1;
        } else if (_wcsicmp(argv[2], L"on") == 0) {
            g27_cfg_set(L"Invert", 1);
            wprintf(L"Invert set to on\n");
        } else if (_wcsicmp(argv[2], L"off") == 0) {
            g27_cfg_set(L"Invert", 0);
            wprintf(L"Invert set to off\n");
        } else {
            wprintf(L"Usage: g27ctl invert on|off\n");
            rc = 1;
        }
    } else if (wcscmp(argv[1], L"gain") == 0) {
        if (argc < 3) {
            wprintf(L"Usage: g27ctl gain 0..100\n");
            rc = 1;
        } else {
            int v = _wtoi(argv[2]);
            if (v < 0 || v > 100) {
                wprintf(L"Invalid value: must be 0..100.\n");
                rc = 1;
            } else {
                g27_cfg_set(L"MasterGain", (DWORD)v);
                wprintf(L"MasterGain set to %d\n", v);
            }
        }
    } else {
        wprintf(L"Unknown command: %ls\n", argv[1]);
        rc = 1;
    }

    LocalFree(argv);
    return rc;
}
