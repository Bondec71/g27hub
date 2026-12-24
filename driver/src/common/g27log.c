#include "g27log.h"
#include "g27cfg.h"

#include <windows.h>
#include <stdio.h>
#include <stdarg.h>
#include <string.h>
#include <wchar.h>

/* pid in the log line = PID of the process that loaded the DLL (useful to tell
   multiple games/instances apart); the configured level (Log) is re-read on every call,
   a negligible cost given the rate limit the callers impose (max 10 lines/s). */
void g27_log(int level, const char *fmt, ...) {
    DWORD configured = g27_cfg_get(L"Log", 0);
    if ((DWORD)level > configured) {
        return;
    }

    WCHAR dir[MAX_PATH];
    DWORD n = GetEnvironmentVariableW(L"LOCALAPPDATA", dir, MAX_PATH);
    if (n == 0 || n >= MAX_PATH) {
        return;
    }
    if (wcslen(dir) + 9 >= MAX_PATH) {
        return;
    }
    wcscat(dir, L"\\g27tool");
    CreateDirectoryW(dir, NULL);

    WCHAR path[MAX_PATH];
    swprintf(path, MAX_PATH, L"%ls\\g27ffb.log", dir);

    HANDLE h = CreateFileW(path, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE,
                            NULL, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        return;
    }

    SYSTEMTIME st;
    GetLocalTime(&st);

    char msg[512];
    va_list args;
    va_start(args, fmt);
    vsnprintf(msg, sizeof(msg), fmt, args);
    va_end(args);
    msg[sizeof(msg) - 1] = 0;

    char line[640];
    snprintf(line, sizeof(line), "%04u-%02u-%02u %02u:%02u:%02u.%03u pid=%lu %s\r\n",
             st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds,
             (unsigned long)GetCurrentProcessId(), msg);
    line[sizeof(line) - 1] = 0;

    DWORD written;
    WriteFile(h, line, (DWORD)strlen(line), &written, NULL);
    CloseHandle(h);
}
