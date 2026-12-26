#ifndef _CRT_SECURE_NO_WARNINGS
#define _CRT_SECURE_NO_WARNINGS
#endif
// Windows platform bridge for Whatfast (Blood 0.0.23).
// Every entry point is prefixed wf_win_ and is declared in pkg/platform/lib.blood.
// On non-Windows targets the same symbols exist as safe stubs so the package
// type-checks everywhere.

#include <stdint.h>
#include <stddef.h>

#ifdef _WIN32
#ifndef PROCESS_SYNCHRONIZE
#define PROCESS_SYNCHRONIZE 0x00100000u
#endif
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0601
#endif
#ifndef _WIN32_IE
#define _WIN32_IE 0x0700
#endif
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <commdlg.h>
#include <tlhelp32.h>
#include <winhttp.h>
#include <mmsystem.h>
#include <wchar.h>
#include <string.h>
#include <stdio.h>
#include <stdlib.h>
#include <stdarg.h>
#else
#include <string.h>
#endif

#if defined(_WIN32)
/* ------------------------------------------------------------------------- */
/* shared helpers                                                            */
/* ------------------------------------------------------------------------- */

static wchar_t *wf_w_from_utf8(const uint8_t *s, uint64_t len) {
    if (len > 0x7FFFFFF0ull) return NULL;
    int n = MultiByteToWideChar(CP_UTF8, 0, (const char *)s, (int)len, NULL, 0);
    if (n <= 0) {
        if (len == 0) return (wchar_t *)calloc(1, sizeof(wchar_t));
        return NULL;
    }
    wchar_t *out = (wchar_t *)malloc(((size_t)n + 1u) * sizeof(wchar_t));
    if (!out) return NULL;
    MultiByteToWideChar(CP_UTF8, 0, (const char *)s, (int)len, out, n);
    out[n] = 0;
    return out;
}

static int wf_utf8_from_w(const wchar_t *w, int wlen, uint8_t *out, uint64_t cap) {
    if (!w) return -1;
    if (wlen < 0) wlen = (int)wcslen(w);
    if (wlen <= 0) return 0;
    int n = WideCharToMultiByte(CP_UTF8, 0, w, wlen, NULL, 0, NULL, NULL);
    if (n <= 0) return -1;
    if ((uint64_t)n > cap) return -2;
    WideCharToMultiByte(CP_UTF8, 0, w, wlen, (char *)out, n, NULL, NULL);
    return n;
}

#define WF_EXE_W "\\\\.\\pipe\\"

/* ------------------------------------------------------------------------- */
/* child processes with piped stdin/stdout/stderr (background drains)        */
/* ------------------------------------------------------------------------- */

#define WF_MAX_PROCS 32
#define WF_BUF_LIMIT (64u * 1024u * 1024u)

typedef struct {
    volatile LONG used; /* 0 free, 1 active, 2 closing */
    HANDLE hProcess;
    DWORD pid;
    HANDLE hStdin;
    HANDLE hStdoutR;
    HANDLE hStderrR;
    CRITICAL_SECTION out_cs;
    CRITICAL_SECTION err_cs;
    CRITICAL_SECTION in_cs;
    char *out_buf;
    size_t out_len;
    size_t out_cap;
    int out_eof;
    char *err_buf;
    size_t err_len;
    size_t err_cap;
    int err_eof;
    char *in_buf;
    size_t in_len;
    size_t in_cap;
    volatile LONG in_closed;
    HANDLE in_ev;
    HANDLE in_thread;
    HANDLE out_thread;
    HANDLE err_thread;
} WfProc;

static WfProc g_procs[WF_MAX_PROCS];

static WfProc *wf_proc_get(int32_t id) {
    if (id < 0 || id >= WF_MAX_PROCS) return NULL;
    if (InterlockedCompareExchange(&g_procs[id].used, 1, 1) != 1) return NULL;
    return &g_procs[id];
}

static void wf_buf_append(char **buf, size_t *len, size_t *cap,
                          const char *data, size_t n) {
    if (!buf || !len || !cap || n == 0) return;
    if (*len >= WF_BUF_LIMIT) return;
    if (n > WF_BUF_LIMIT - *len) n = WF_BUF_LIMIT - *len;
    if (*len + n > *cap) {
        size_t nc = *cap ? *cap : 4096u;
        while (nc < *len + n) {
            if (nc > WF_BUF_LIMIT / 2u) { nc = WF_BUF_LIMIT; break; }
            nc *= 2u;
        }
        if (nc < *len + n) nc = *len + n;
        if (nc > WF_BUF_LIMIT) nc = WF_BUF_LIMIT;
        if (nc < *len + n) return;
        char *nb = (char *)realloc(*buf, nc);
        if (!nb) return;
        *buf = nb;
        *cap = nc;
    }
    memcpy(*buf + *len, data, n);
    *len += n;
}

typedef struct {
    int idx;
    int which; /* 0 stdout, 1 stderr */
} WfReaderArg;

static DWORD WINAPI wf_proc_reader_thread(LPVOID param) {
    WfReaderArg *a = (WfReaderArg *)param;
    int idx = a->idx;
    int which = a->which;
    free(a);
    WfProc *p = &g_procs[idx];
    HANDLE h = which == 0 ? p->hStdoutR : p->hStderrR;
    CRITICAL_SECTION *cs = which == 0 ? &p->out_cs : &p->err_cs;
    char **buf = which == 0 ? &p->out_buf : &p->err_buf;
    size_t *len = which == 0 ? &p->out_len : &p->err_len;
    size_t *cap = which == 0 ? &p->out_cap : &p->err_cap;
    char tmp[16384];
    for (;;) {
        DWORD got = 0;
        BOOL ok = ReadFile(h, tmp, (DWORD)sizeof(tmp), &got, NULL);
        if (!ok || got == 0) break;
        EnterCriticalSection(cs);
        wf_buf_append(buf, len, cap, tmp, (size_t)got);
        LeaveCriticalSection(cs);
    }
    EnterCriticalSection(cs);
    if (which == 0) p->out_eof = 1;
    else p->err_eof = 1;
    LeaveCriticalSection(cs);
    return 0;
}

static DWORD WINAPI wf_proc_writer_thread(LPVOID param) {
    int idx = (int)(intptr_t)param;
    WfProc *p = &g_procs[idx];
    char local[32768];
    for (;;) {
        size_t n = 0;
        int closed = 0;
        EnterCriticalSection(&p->in_cs);
        if (p->in_len > 0) {
            n = p->in_len > sizeof(local) ? sizeof(local) : p->in_len;
            memcpy(local, p->in_buf, n);
            memmove(p->in_buf, p->in_buf + n, p->in_len - n);
            p->in_len -= n;
        }
        closed = p->in_closed;
        LeaveCriticalSection(&p->in_cs);
        if (n > 0) {
            size_t off = 0;
            while (off < n) {
                DWORD wrote = 0;
                if (!WriteFile(p->hStdin, local + off, (DWORD)(n - off), &wrote, NULL) || wrote == 0) {
                    InterlockedExchange(&p->in_closed, 1);
                    return 0;
                }
                off += (size_t)wrote;
            }
            continue;
        }
        if (closed) return 0;
        WaitForSingleObject(p->in_ev, 200);
    }
}

int32_t wf_win_proc_spawn(const uint8_t *exe, uint64_t exe_len,
                          const uint8_t *args, uint64_t args_len,
                          const uint8_t *cwd, uint64_t cwd_len) {
    if (!exe || exe_len == 0) return -1;
    wchar_t *wexe = wf_w_from_utf8(exe, exe_len);
    if (!wexe) return -1;
    char *args_utf8 = (char *)malloc((size_t)args_len + 1u);
    if (!args_utf8) { free(wexe); return -1; }
    if (args_len > 0 && args) memcpy(args_utf8, args, (size_t)args_len);
    args_utf8[args_len] = 0;
    wchar_t *wargs = wf_w_from_utf8((const uint8_t *)args_utf8, args_len);
    free(args_utf8);
    if (!wargs) { free(wexe); return -1; }
    wchar_t *wcwd = NULL;
    if (cwd && cwd_len > 0) {
        wcwd = wf_w_from_utf8(cwd, cwd_len);
        if (!wcwd) { free(wexe); free(wargs); return -1; }
    }

    size_t cmd_chars = wcslen(wexe) + wcslen(wargs) + 8u;
    wchar_t *cmdline = (wchar_t *)malloc(cmd_chars * sizeof(wchar_t));
    if (!cmdline) { free(wexe); free(wargs); free(wcwd); return -1; }
    cmdline[0] = 0;
    wcscat(cmdline, L"\"");
    wcscat(cmdline, wexe);
    wcscat(cmdline, L"\"");
    if (wcslen(wargs) > 0) {
        wcscat(cmdline, L" ");
        wcscat(cmdline, wargs);
    }

    int slot = -1;
    for (int i = 0; i < WF_MAX_PROCS; i++) {
        if (InterlockedCompareExchange(&g_procs[i].used, 1, 0) == 0) { slot = i; break; }
    }
    if (slot < 0) { free(cmdline); free(wexe); free(wargs); free(wcwd); return -2; }
    WfProc *p = &g_procs[slot];
    memset(p, 0, sizeof(*p));
    p->used = 1;
    p->hStdin = INVALID_HANDLE_VALUE;
    p->hStdoutR = INVALID_HANDLE_VALUE;
    p->hStderrR = INVALID_HANDLE_VALUE;

    SECURITY_ATTRIBUTES sa;
    memset(&sa, 0, sizeof(sa));
    sa.nLength = sizeof(sa);
    sa.bInheritHandle = TRUE;
    HANDLE in_r = INVALID_HANDLE_VALUE, in_w = INVALID_HANDLE_VALUE;
    HANDLE out_r = INVALID_HANDLE_VALUE, out_w = INVALID_HANDLE_VALUE;
    HANDLE err_r = INVALID_HANDLE_VALUE, err_w = INVALID_HANDLE_VALUE;
    if (!CreatePipe(&in_r, &in_w, &sa, 0) ||
        !CreatePipe(&out_r, &out_w, &sa, 0) ||
        !CreatePipe(&err_r, &err_w, &sa, 0)) {
        goto fail;
    }
    SetHandleInformation(in_w, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(out_r, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(err_r, HANDLE_FLAG_INHERIT, 0);

    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof(si));
    memset(&pi, 0, sizeof(pi));
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = in_r;
    si.hStdOutput = out_w;
    si.hStdError = err_w;

    BOOL ok = CreateProcessW(wexe, cmdline, NULL, NULL, TRUE,
                             CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                             NULL, wcwd, &si, &pi);
    CloseHandle(in_r);
    CloseHandle(out_w);
    CloseHandle(err_w);
    in_r = out_w = err_w = INVALID_HANDLE_VALUE;
    if (!ok) goto fail;

    p->hProcess = pi.hProcess;
    p->pid = pi.dwProcessId;
    CloseHandle(pi.hThread);
    p->hStdin = in_w;
    p->hStdoutR = out_r;
    p->hStderrR = err_r;
    in_w = out_r = err_r = INVALID_HANDLE_VALUE;

    InitializeCriticalSection(&p->out_cs);
    InitializeCriticalSection(&p->err_cs);
    InitializeCriticalSection(&p->in_cs);
    p->in_ev = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!p->in_ev) goto fail_after_init;

    {
        WfReaderArg *a0 = (WfReaderArg *)malloc(sizeof(WfReaderArg));
        WfReaderArg *a1 = (WfReaderArg *)malloc(sizeof(WfReaderArg));
        if (!a0 || !a1) { free(a0); free(a1); goto fail_after_init; }
        a0->idx = slot; a0->which = 0;
        a1->idx = slot; a1->which = 1;
        p->out_thread = CreateThread(NULL, 0, wf_proc_reader_thread, a0, 0, NULL);
        if (!p->out_thread) { free(a0); free(a1); goto fail_after_init; }
        p->err_thread = CreateThread(NULL, 0, wf_proc_reader_thread, a1, 0, NULL);
        if (!p->err_thread) { free(a1); goto fail_after_init; }
    }
    p->in_thread = CreateThread(NULL, 0, wf_proc_writer_thread, (LPVOID)(intptr_t)slot, 0, NULL);
    if (!p->in_thread) goto fail_after_init;

    free(cmdline);
    free(wexe);
    free(wargs);
    free(wcwd);
    return slot;

fail_after_init:
    if (p->hProcess) { TerminateProcess(p->hProcess, 1); WaitForSingleObject(p->hProcess, 1000); CloseHandle(p->hProcess); p->hProcess = NULL; }
    if (p->in_thread) CloseHandle(p->in_thread);
    if (p->out_thread) CloseHandle(p->out_thread);
    if (p->err_thread) CloseHandle(p->err_thread);
    if (p->in_ev) CloseHandle(p->in_ev);
    if (p->hStdin != INVALID_HANDLE_VALUE) CloseHandle(p->hStdin);
    if (p->hStdoutR != INVALID_HANDLE_VALUE) CloseHandle(p->hStdoutR);
    if (p->hStderrR != INVALID_HANDLE_VALUE) CloseHandle(p->hStderrR);
    DeleteCriticalSection(&p->out_cs);
    DeleteCriticalSection(&p->err_cs);
    DeleteCriticalSection(&p->in_cs);
    free(p->out_buf); free(p->err_buf); free(p->in_buf);
    free(cmdline); free(wexe); free(wargs); free(wcwd);
    p->used = 0;
    return -1;

fail:
    if (in_r != INVALID_HANDLE_VALUE) CloseHandle(in_r);
    if (in_w != INVALID_HANDLE_VALUE) CloseHandle(in_w);
    if (out_r != INVALID_HANDLE_VALUE) CloseHandle(out_r);
    if (out_w != INVALID_HANDLE_VALUE) CloseHandle(out_w);
    if (err_r != INVALID_HANDLE_VALUE) CloseHandle(err_r);
    if (err_w != INVALID_HANDLE_VALUE) CloseHandle(err_w);
    free(cmdline); free(wexe); free(wargs); free(wcwd);
    p->used = 0;
    return -1;
}

int32_t wf_win_proc_write(int32_t id, const uint8_t *bytes, uint64_t len) {
    WfProc *p = wf_proc_get(id);
    if (!p) return -2;
    if (len == 0) return 0;
    if (!bytes) return -2;
    if (len > 16ull * 1024ull * 1024ull) return -3;
    EnterCriticalSection(&p->in_cs);
    if (p->in_closed) { LeaveCriticalSection(&p->in_cs); return -2; }
    if (p->in_len + (size_t)len > WF_BUF_LIMIT) {
        LeaveCriticalSection(&p->in_cs);
        return -3;
    }
    if (p->in_len + (size_t)len > p->in_cap) {
        size_t nc = p->in_cap ? p->in_cap : 4096u;
        while (nc < p->in_len + (size_t)len) {
            if (nc > WF_BUF_LIMIT / 2u) { nc = WF_BUF_LIMIT; break; }
            nc *= 2u;
        }
        if (nc < p->in_len + (size_t)len) nc = p->in_len + (size_t)len;
        if (nc > WF_BUF_LIMIT) nc = WF_BUF_LIMIT;
        char *nb = (char *)realloc(p->in_buf, nc);
        if (!nb) { LeaveCriticalSection(&p->in_cs); return -4; }
        p->in_buf = nb;
        p->in_cap = nc;
    }
    memcpy(p->in_buf + p->in_len, bytes, (size_t)len);
    p->in_len += (size_t)len;
    LeaveCriticalSection(&p->in_cs);
    SetEvent(p->in_ev);
    return (int32_t)len;
}

static int32_t wf_proc_read_stream(WfProc *p, int which, uint8_t *out, uint64_t cap) {
    CRITICAL_SECTION *cs = which == 0 ? &p->out_cs : &p->err_cs;
    char **buf = which == 0 ? &p->out_buf : &p->err_buf;
    size_t *len = which == 0 ? &p->out_len : &p->err_len;
    int *eof = which == 0 ? &p->out_eof : &p->err_eof;
    if (cap == 0) return 0;
    if (!out) return -2;
    EnterCriticalSection(cs);
    if (*len > 0) {
        size_t n = *len < (size_t)cap ? *len : (size_t)cap;
        memcpy(out, *buf, n);
        memmove(*buf, *buf + n, *len - n);
        *len -= n;
        LeaveCriticalSection(cs);
        return (int32_t)n;
    }
    int e = *eof;
    LeaveCriticalSection(cs);
    return e ? -1 : 0;
}

int32_t wf_win_proc_read(int32_t id, uint8_t *out, uint64_t cap) {
    WfProc *p = wf_proc_get(id);
    if (!p) return -2;
    return wf_proc_read_stream(p, 0, out, cap);
}

int32_t wf_win_proc_read_err(int32_t id, uint8_t *out, uint64_t cap) {
    WfProc *p = wf_proc_get(id);
    if (!p) return -2;
    return wf_proc_read_stream(p, 1, out, cap);
}

int32_t wf_win_proc_alive(int32_t id) {
    WfProc *p = wf_proc_get(id);
    if (!p || !p->hProcess) return 0;
    return WaitForSingleObject(p->hProcess, 0) == WAIT_TIMEOUT ? 1 : 0;
}

int32_t wf_win_proc_exit_code(int32_t id) {
    WfProc *p = wf_proc_get(id);
    if (!p || !p->hProcess) return -2;
    DWORD code = 0;
    if (!GetExitCodeProcess(p->hProcess, &code)) return -1;
    return (int32_t)code;
}

int32_t wf_win_proc_kill(int32_t id) {
    WfProc *p = wf_proc_get(id);
    if (!p || !p->hProcess) return 0;
    if (WaitForSingleObject(p->hProcess, 0) == WAIT_TIMEOUT) {
        TerminateProcess(p->hProcess, 1);
        WaitForSingleObject(p->hProcess, 1500);
    }
    return 1;
}

int32_t wf_win_proc_close(int32_t id) {
    if (id < 0 || id >= WF_MAX_PROCS) return 0;
    WfProc *p = &g_procs[id];
    if (InterlockedCompareExchange(&p->used, 2, 1) != 1) return 0;
    if (p->hProcess) {
        if (WaitForSingleObject(p->hProcess, 0) == WAIT_TIMEOUT) {
            TerminateProcess(p->hProcess, 1);
            WaitForSingleObject(p->hProcess, 1500);
        }
    }
    InterlockedExchange(&p->in_closed, 1);
    if (p->in_ev) SetEvent(p->in_ev);
    if (p->in_thread) { WaitForSingleObject(p->in_thread, 2000); CloseHandle(p->in_thread); }
    if (p->out_thread) { WaitForSingleObject(p->out_thread, 2000); CloseHandle(p->out_thread); }
    if (p->err_thread) { WaitForSingleObject(p->err_thread, 2000); CloseHandle(p->err_thread); }
    if (p->hProcess) CloseHandle(p->hProcess);
    if (p->hStdin != INVALID_HANDLE_VALUE) CloseHandle(p->hStdin);
    if (p->hStdoutR != INVALID_HANDLE_VALUE) CloseHandle(p->hStdoutR);
    if (p->hStderrR != INVALID_HANDLE_VALUE) CloseHandle(p->hStderrR);
    if (p->in_ev) CloseHandle(p->in_ev);
    DeleteCriticalSection(&p->out_cs);
    DeleteCriticalSection(&p->err_cs);
    DeleteCriticalSection(&p->in_cs);
    free(p->out_buf); free(p->err_buf); free(p->in_buf);
    memset(p, 0, sizeof(*p));
    InterlockedExchange(&p->used, 0);
    return 1;
}

/* ------------------------------------------------------------------------- */
/* named pipe client                                                         */
/* ------------------------------------------------------------------------- */

#define WF_MAX_PIPES 32
static HANDLE g_pipes[WF_MAX_PIPES];
static SRWLOCK g_pipe_lock = SRWLOCK_INIT;

int32_t wf_win_pipe_connect(const uint8_t *name, uint64_t len, int32_t timeout_ms) {
    if (!name || len == 0) return -1;
    wchar_t *w = wf_w_from_utf8(name, len);
    if (!w) return -1;
    wchar_t path[512];
    const wchar_t *prefix = L"\\\\.\\pipe\\";
    if (wcsncmp(w, prefix, 9) == 0) {
        lstrcpynW(path, w, 512);
    } else {
        lstrcpynW(path, prefix, 512);
        size_t plen = wcslen(path);
        lstrcpynW(path + plen, w, (int)(512 - plen));
    }
    free(w);
    HANDLE h = INVALID_HANDLE_VALUE;
    for (int attempt = 0; attempt < 2; attempt++) {
        h = CreateFileW(path, GENERIC_READ | GENERIC_WRITE, 0, NULL,
                        OPEN_EXISTING, 0, NULL);
        if (h != INVALID_HANDLE_VALUE) break;
        DWORD err = GetLastError();
        if (err == ERROR_PIPE_BUSY && timeout_ms > 0 && attempt == 0) {
            WaitNamedPipeW(path, (DWORD)timeout_ms);
            continue;
        }
        break;
    }
    if (h == INVALID_HANDLE_VALUE) return -1;
    AcquireSRWLockExclusive(&g_pipe_lock);
    int slot = -1;
    for (int i = 0; i < WF_MAX_PIPES; i++) {
        if (g_pipes[i] == NULL) { g_pipes[i] = h; slot = i; break; }
    }
    ReleaseSRWLockExclusive(&g_pipe_lock);
    if (slot < 0) {
        CloseHandle(h);
        return -2;
    }
    return slot;
}

static HANDLE wf_pipe_get(int32_t id) {
    if (id < 0 || id >= WF_MAX_PIPES) return NULL;
    AcquireSRWLockShared(&g_pipe_lock);
    HANDLE h = g_pipes[id];
    ReleaseSRWLockShared(&g_pipe_lock);
    return h;
}

int32_t wf_win_pipe_read(int32_t id, uint8_t *out, uint64_t cap) {
    HANDLE h = wf_pipe_get(id);
    if (!h) return -2;
    if (cap == 0) return 0;
    if (!out) return -2;
    DWORD avail = 0;
    if (!PeekNamedPipe(h, NULL, 0, NULL, &avail, NULL)) return -1;
    if (avail == 0) return 0;
    DWORD want = avail > (DWORD)cap ? (DWORD)cap : avail;
    DWORD got = 0;
    if (!ReadFile(h, out, want, &got, NULL)) return -1;
    return (int32_t)got;
}

int32_t wf_win_pipe_write(int32_t id, const uint8_t *bytes, uint64_t len) {
    HANDLE h = wf_pipe_get(id);
    if (!h) return -2;
    if (len == 0) return 0;
    if (!bytes) return -2;
    size_t off = 0;
    while (off < (size_t)len) {
        DWORD chunk = (DWORD)((len - off) > 0x1000000ull ? 0x1000000u : (len - off));
        DWORD wrote = 0;
        if (!WriteFile(h, bytes + off, chunk, &wrote, NULL) || wrote == 0) return -1;
        off += wrote;
    }
    return (int32_t)len;
}

int32_t wf_win_pipe_close(int32_t id) {
    if (id < 0 || id >= WF_MAX_PIPES) return 0;
    AcquireSRWLockExclusive(&g_pipe_lock);
    HANDLE h = g_pipes[id];
    g_pipes[id] = NULL;
    ReleaseSRWLockExclusive(&g_pipe_lock);
    if (!h) return 0;
    CloseHandle(h);
    return 1;
}

/* ------------------------------------------------------------------------- */
/* stray whatfast-backend processes                                          */
/* ------------------------------------------------------------------------- */

int32_t wf_win_kill_stray_backends(void) {
    DWORD self = GetCurrentProcessId();
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snap == INVALID_HANDLE_VALUE) return 0;
    PROCESSENTRY32W entry;
    memset(&entry, 0, sizeof(entry));
    entry.dwSize = sizeof(entry);
    int32_t killed = 0;
    if (Process32FirstW(snap, &entry)) {
        do {
            DWORD pid = entry.th32ProcessID;
            if (pid == 0 || pid == self) continue;
            if (_wcsnicmp(entry.szExeFile, L"whatfast-backend", 16) != 0) continue;
            HANDLE h = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, FALSE, pid);
            if (!h) continue;
            if (TerminateProcess(h, 1)) {
                WaitForSingleObject(h, 1500);
                killed++;
            }
            CloseHandle(h);
        } while (Process32NextW(snap, &entry));
    }
    CloseHandle(snap);
    Sleep(killed > 0 ? 250u : 80u);
    return killed;
}

/* ------------------------------------------------------------------------- */
/* single instance lock                                                      */
/* ------------------------------------------------------------------------- */

uint32_t wf_win_current_pid(void) {
    return (uint32_t)GetCurrentProcessId();
}

static int wf_exe_basename_utf8(char *out, size_t cap) {
    wchar_t buf[2048];
    DWORD n = GetModuleFileNameW(NULL, buf, (DWORD)(sizeof(buf) / sizeof(buf[0])));
    if (n == 0 || n >= sizeof(buf) / sizeof(buf[0])) {
        if (cap > 0) out[0] = 0;
        return 0;
    }
    buf[n] = 0;
    wchar_t *base = buf;
    for (wchar_t *p = buf; *p; ++p) {
        if (*p == L'\\' || *p == L'/') base = p + 1;
    }
    int got = WideCharToMultiByte(CP_UTF8, 0, base, -1, out, (int)cap, NULL, NULL);
    if (got <= 0) { if (cap > 0) out[0] = 0; return 0; }
    return 1;
}

static int wf_read_owner(const wchar_t *path, uint32_t *pid, char *prog, size_t prog_cap) {
    HANDLE h = CreateFileW(path, GENERIC_READ,
                           FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                           NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) return 0;
    char buf[1024];
    DWORD got = 0;
    BOOL ok = ReadFile(h, buf, (DWORD)(sizeof(buf) - 1u), &got, NULL);
    CloseHandle(h);
    if (!ok || got == 0) return 0;
    buf[got] = 0;
    char *p = buf;
    while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
    if (*p < '0' || *p > '9') return 0;
    unsigned long v = strtoul(p, &p, 10);
    while (*p == ' ' || *p == '\t') p++;
    size_t i = 0;
    while (*p && *p != ' ' && *p != '\t' && *p != '\r' && *p != '\n' && i + 1 < prog_cap) {
        prog[i++] = *p++;
    }
    prog[i] = 0;
    *pid = (uint32_t)v;
    return 1;
}

static int wf_owner_alive(uint32_t pid, const char *prog) {
    HANDLE h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!h) return GetLastError() == ERROR_ACCESS_DENIED;
    DWORD code = 0;
    int got = GetExitCodeProcess(h, &code) ? 1 : 0;
    wchar_t wpath[2048];
    DWORD wlen = (DWORD)(sizeof(wpath) / sizeof(wpath[0]));
    int named = QueryFullProcessImageNameW(h, 0, wpath, &wlen);
    CloseHandle(h);
    if (!got || code != STILL_ACTIVE) return 0;
    if (prog && prog[0] && named) {
        wchar_t *base = wpath;
        for (DWORD i = 0; i < wlen; ++i) {
            if (wpath[i] == L'\\' || wpath[i] == L'/') base = wpath + i + 1;
        }
        char name[512];
        int n = WideCharToMultiByte(CP_UTF8, 0, base, -1, name, (int)sizeof(name), NULL, NULL);
        if (n > 0) {
            if (_stricmp(name, prog) != 0) return 0;
        }
    }
    return 1;
}

int32_t wf_win_instance_lock(const uint8_t *path, uint64_t len) {
    if (!path || len == 0) return -1;
    wchar_t *wp = wf_w_from_utf8(path, len);
    if (!wp) return -1;
    uint32_t pid = 0;
    char prog[512];
    prog[0] = 0;
    if (wf_read_owner(wp, &pid, prog, sizeof(prog)) &&
        pid != GetCurrentProcessId() && wf_owner_alive(pid, prog)) {
        free(wp);
        return 0;
    }
    if (wf_read_owner(wp, &pid, prog, sizeof(prog))) {
        DeleteFileW(wp);
    }
    HANDLE h = CreateFileW(wp, GENERIC_WRITE, 0, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        DWORD err = GetLastError();
        free(wp);
        return (err == ERROR_FILE_EXISTS || err == ERROR_ALREADY_EXISTS) ? 0 : -1;
    }
    char name[512];
    if (!wf_exe_basename_utf8(name, sizeof(name))) {
        strcpy(name, "whatfast.exe");
    }
    char line[768];
    int n = snprintf(line, sizeof(line), "%lu %s\n", (unsigned long)GetCurrentProcessId(), name);
    if (n > 0) {
        DWORD wrote = 0;
        WriteFile(h, line, (DWORD)n, &wrote, NULL);
        FlushFileBuffers(h);
    }
    CloseHandle(h);
    free(wp);
    return 1;
}

int32_t wf_win_instance_release(const uint8_t *path, uint64_t len) {
    if (!path || len == 0) return 0;
    wchar_t *wp = wf_w_from_utf8(path, len);
    if (!wp) return 0;
    uint32_t pid = 0;
    char prog[512];
    prog[0] = 0;
    int ok = 0;
    if (wf_read_owner(wp, &pid, prog, sizeof(prog)) && pid == GetCurrentProcessId()) {
        if (DeleteFileW(wp)) ok = 1;
    }
    free(wp);
    return ok;
}

int32_t wf_win_instance_is_running(const uint8_t *path, uint64_t len) {
    if (!path || len == 0) return 0;
    wchar_t *wp = wf_w_from_utf8(path, len);
    if (!wp) return 0;
    uint32_t pid = 0;
    char prog[512];
    prog[0] = 0;
    int running = 0;
    if (wf_read_owner(wp, &pid, prog, sizeof(prog)) &&
        pid != GetCurrentProcessId() && wf_owner_alive(pid, prog)) {
        running = 1;
    }
    free(wp);
    return running;
}

typedef struct {
    DWORD pid;
    HWND hwnd;
} WfWindowSearch;

static BOOL CALLBACK wf_find_window_cb(HWND hwnd, LPARAM lp) {
    WfWindowSearch *s = (WfWindowSearch *)lp;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid != s->pid) return TRUE;
    if (GetWindowTextLengthW(hwnd) <= 0) return TRUE;
    s->hwnd = hwnd;
    return FALSE;
}

int32_t wf_win_show_running_instance(const uint8_t *path, uint64_t len) {
    if (!path || len == 0) return 0;
    wchar_t *wp = wf_w_from_utf8(path, len);
    if (!wp) return 0;
    uint32_t pid = 0;
    char prog[512];
    prog[0] = 0;
    int found = 0;
    if (wf_read_owner(wp, &pid, prog, sizeof(prog))) {
        WfWindowSearch s;
        s.pid = pid;
        s.hwnd = NULL;
        EnumWindows(wf_find_window_cb, (LPARAM)&s);
        if (s.hwnd) {
            ShowWindow(s.hwnd, SW_SHOW);
            ShowWindow(s.hwnd, SW_RESTORE);
            SetForegroundWindow(s.hwnd);
            found = 1;
        }
    }
    free(wp);
    return found;
}

/* ------------------------------------------------------------------------- */
/* clipboard                                                                 */
/* ------------------------------------------------------------------------- */

static int wf_clip_open(void) {
    for (int i = 0; i < 20; i++) {
        if (OpenClipboard(NULL)) return 1;
        Sleep(10);
    }
    return 0;
}

int32_t wf_win_clipboard_set_text(const uint8_t *text, uint64_t len) {
    if (!text && len > 0) return 0;
    if (len > 16ull * 1024ull * 1024ull) return 0;
    int wlen = MultiByteToWideChar(CP_UTF8, 0, (const char *)text, (int)len, NULL, 0);
    if (wlen <= 0 && len > 0) return 0;
    SIZE_T bytes = ((SIZE_T)wlen + 1u) * sizeof(wchar_t);
    HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (!h) return 0;
    wchar_t *p = (wchar_t *)GlobalLock(h);
    if (!p) { GlobalFree(h); return 0; }
    if (wlen > 0) MultiByteToWideChar(CP_UTF8, 0, (const char *)text, (int)len, p, wlen);
    p[wlen] = 0;
    GlobalUnlock(h);
    if (!wf_clip_open()) { GlobalFree(h); return 0; }
    EmptyClipboard();
    if (!SetClipboardData(CF_UNICODETEXT, h)) {
        CloseClipboard();
        GlobalFree(h);
        return 0;
    }
    CloseClipboard();
    return 1;
}

int32_t wf_win_clipboard_get_text(uint8_t *out, uint64_t cap) {
    if (!wf_clip_open()) return -1;
    HANDLE h = GetClipboardData(CF_UNICODETEXT);
    if (!h) { CloseClipboard(); return 0; }
    const wchar_t *w = (const wchar_t *)GlobalLock(h);
    if (!w) { CloseClipboard(); return -1; }
    int wlen = (int)wcslen(w);
    int n = -1;
    if (!out || cap == 0) {
        n = (wlen == 0) ? 0 : -2;
    } else {
        n = wf_utf8_from_w(w, wlen, out, cap);
    }
    GlobalUnlock(h);
    CloseClipboard();
    return (int32_t)n;
}

int32_t wf_win_clipboard_has_image(void) {
    if (!wf_clip_open()) return 0;
    BOOL has = IsClipboardFormatAvailable(CF_DIB) ||
               IsClipboardFormatAvailable(CF_DIBV5) ||
               IsClipboardFormatAvailable(CF_BITMAP);
    CloseClipboard();
    return has ? 1 : 0;
}

/* ---- minimal PNG encoder (stored zlib blocks, no external dependency) ---- */

typedef struct {
    uint8_t *data;
    size_t len;
    size_t cap;
    int failed;
} WfBuf;

static void wf_buf_put(WfBuf *b, const void *src, size_t n) {
    if (b->failed || n == 0) return;
    if (b->len + n > b->cap) {
        size_t nc = b->cap ? b->cap : 4096u;
        while (nc < b->len + n) nc *= 2u;
        uint8_t *nb = (uint8_t *)realloc(b->data, nc);
        if (!nb) { b->failed = 1; return; }
        b->data = nb;
        b->cap = nc;
    }
    memcpy(b->data + b->len, src, n);
    b->len += n;
}

static void wf_buf_byte(WfBuf *b, uint8_t v) { wf_buf_put(b, &v, 1); }

static void wf_buf_u32be(WfBuf *b, uint32_t v) {
    uint8_t x[4];
    x[0] = (uint8_t)(v >> 24);
    x[1] = (uint8_t)(v >> 16);
    x[2] = (uint8_t)(v >> 8);
    x[3] = (uint8_t)v;
    wf_buf_put(b, x, 4);
}

static uint32_t wf_crc32_update(uint32_t crc, const uint8_t *d, size_t n) {
    crc = ~crc;
    for (size_t i = 0; i < n; i++) {
        crc ^= d[i];
        for (int k = 0; k < 8; k++) {
            uint32_t mask = 0u - (crc & 1u);
            crc = (crc >> 1) ^ (0xEDB88320u & mask);
        }
    }
    return ~crc;
}

static uint32_t wf_adler32(const uint8_t *d, size_t n) {
    uint32_t a = 1, b = 0;
    for (size_t i = 0; i < n; i++) {
        a = (a + d[i]) % 65521u;
        b = (b + a) % 65521u;
    }
    return (b << 16) | a;
}

static void wf_png_chunk(WfBuf *out, const char type[4], const uint8_t *data, size_t len) {
    wf_buf_u32be(out, (uint32_t)len);
    size_t start = out->len;
    wf_buf_put(out, type, 4);
    if (len > 0) wf_buf_put(out, data, len);
    uint32_t crc = wf_crc32_update(0, out->data + start, 4u + len);
    wf_buf_u32be(out, crc);
}

static int wf_write_file_bytes(const wchar_t *path, const uint8_t *data, size_t len) {
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) return 0;
    size_t off = 0;
    int ok = 1;
    while (off < len) {
        DWORD chunk = (DWORD)((len - off) > 0x100000u ? 0x100000u : (len - off));
        DWORD wrote = 0;
        if (!WriteFile(h, data + off, chunk, &wrote, NULL) || wrote == 0) { ok = 0; break; }
        off += wrote;
    }
    CloseHandle(h);
    if (!ok) DeleteFileW(path);
    return ok;
}

static int wf_encode_png(const uint8_t *rgba, int width, int height,
                         uint8_t **out_png, size_t *out_len) {
    size_t stride = (size_t)width * 4u;
    size_t row = stride + 1u;
    if ((size_t)height > (size_t)-1 / row) return 0;
    size_t raw_len = row * (size_t)height;
    uint8_t *raw = (uint8_t *)malloc(raw_len);
    if (!raw) return 0;
    for (int y = 0; y < height; y++) {
        uint8_t *dst = raw + (size_t)y * row;
        dst[0] = 0; /* filter None */
        memcpy(dst + 1, rgba + (size_t)y * stride, stride);
    }

    WfBuf z = {0};
    wf_buf_byte(&z, 0x78);
    wf_buf_byte(&z, 0x01);
    size_t off = 0;
    while (off < raw_len) {
        size_t chunk = raw_len - off;
        if (chunk > 65535u) chunk = 65535u;
        uint8_t header = (off + chunk == raw_len) ? 1u : 0u;
        wf_buf_byte(&z, header);
        uint8_t lens[4];
        uint16_t len16 = (uint16_t)chunk;
        uint16_t nlen16 = (uint16_t)(~len16);
        lens[0] = (uint8_t)(len16 & 0xFF);
        lens[1] = (uint8_t)(len16 >> 8);
        lens[2] = (uint8_t)(nlen16 & 0xFF);
        lens[3] = (uint8_t)(nlen16 >> 8);
        wf_buf_put(&z, lens, 4);
        wf_buf_put(&z, raw + off, chunk);
        off += chunk;
    }
    uint32_t adler = wf_adler32(raw, raw_len);
    uint8_t ad[4];
    ad[0] = (uint8_t)(adler >> 24);
    ad[1] = (uint8_t)(adler >> 16);
    ad[2] = (uint8_t)(adler >> 8);
    ad[3] = (uint8_t)adler;
    wf_buf_put(&z, ad, 4);
    free(raw);
    if (z.failed) { free(z.data); return 0; }

    WfBuf png = {0};
    static const uint8_t sig[8] = {0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A};
    wf_buf_put(&png, sig, 8);
    uint8_t ihdr[13];
    ihdr[0] = (uint8_t)((uint32_t)width >> 24);
    ihdr[1] = (uint8_t)((uint32_t)width >> 16);
    ihdr[2] = (uint8_t)((uint32_t)width >> 8);
    ihdr[3] = (uint8_t)(uint32_t)width;
    ihdr[4] = (uint8_t)((uint32_t)height >> 24);
    ihdr[5] = (uint8_t)((uint32_t)height >> 16);
    ihdr[6] = (uint8_t)((uint32_t)height >> 8);
    ihdr[7] = (uint8_t)(uint32_t)height;
    ihdr[8] = 8;  /* bit depth */
    ihdr[9] = 6;  /* RGBA */
    ihdr[10] = 0;
    ihdr[11] = 0;
    ihdr[12] = 0;
    wf_png_chunk(&png, "IHDR", ihdr, 13);
    wf_png_chunk(&png, "IDAT", z.data, z.len);
    wf_png_chunk(&png, "IEND", NULL, 0);
    free(z.data);
    if (png.failed) { free(png.data); return 0; }
    *out_png = png.data;
    *out_len = png.len;
    return 1;
}

int32_t wf_win_clipboard_save_png(const uint8_t *path, uint64_t len) {
    if (!path || len == 0) return -1;
    if (!wf_clip_open()) return -1;
    HANDLE h = GetClipboardData(CF_DIB);
    int is_v5 = 0;
    if (!h) { h = GetClipboardData(CF_DIBV5); is_v5 = 1; }
    if (!h) { CloseClipboard(); return 0; }
    const uint8_t *base = (const uint8_t *)GlobalLock(h);
    SIZE_T total = base ? GlobalSize(h) : 0;
    if (!base || total < 40) {
        if (base) GlobalUnlock(h);
        CloseClipboard();
        return -1;
    }
    uint32_t hdr = 0;
    int32_t w = 0, hraw = 0;
    uint16_t bpp = 0;
    uint32_t comp = 0;
    memcpy(&hdr, base + 0, 4);
    memcpy(&w, base + 4, 4);
    memcpy(&hraw, base + 8, 4);
    memcpy(&bpp, base + 14, 2);
    memcpy(&comp, base + 16, 4);
    if (is_v5 && hdr < 124) hdr = 124;
    int height = hraw < 0 ? -hraw : hraw;
    if (w <= 0 || height <= 0 || w > 16384 || height > 16384 ||
        !(bpp == 24 || bpp == 32) ||
        !(comp == 0 || (bpp == 32 && comp == 3))) {
        GlobalUnlock(h);
        CloseClipboard();
        return -1;
    }
    size_t offset = hdr;
    if (comp == 3 && hdr == 40) offset += 12;
    size_t row_stride = (((size_t)w * (size_t)bpp) + 31u) / 32u * 4u;
    if (offset > total || row_stride * (size_t)height > total - offset) {
        GlobalUnlock(h);
        CloseClipboard();
        return -1;
    }
    uint8_t *rgba = (uint8_t *)malloc((size_t)w * (size_t)height * 4u);
    if (!rgba) {
        GlobalUnlock(h);
        CloseClipboard();
        return -1;
    }
    const uint8_t *pixels = base + offset;
    for (int y = 0; y < height; y++) {
        int src_row = hraw > 0 ? (height - 1 - y) : y;
        const uint8_t *src = pixels + (size_t)src_row * row_stride;
        uint8_t *dst = rgba + (size_t)y * (size_t)w * 4u;
        for (int x = 0; x < w; x++) {
            if (bpp == 32) {
                dst[x * 4 + 0] = src[x * 4 + 2];
                dst[x * 4 + 1] = src[x * 4 + 1];
                dst[x * 4 + 2] = src[x * 4 + 0];
                dst[x * 4 + 3] = 255;
            } else {
                dst[x * 4 + 0] = src[x * 3 + 2];
                dst[x * 4 + 1] = src[x * 3 + 1];
                dst[x * 4 + 2] = src[x * 3 + 0];
                dst[x * 4 + 3] = 255;
            }
        }
    }
    GlobalUnlock(h);
    CloseClipboard();

    wchar_t *wp = wf_w_from_utf8(path, len);
    if (!wp) { free(rgba); return -1; }
    uint8_t *png = NULL;
    size_t png_len = 0;
    int ok = wf_encode_png(rgba, w, height, &png, &png_len);
    free(rgba);
    if (!ok || !png) { free(wp); return -1; }
    int wrote = wf_write_file_bytes(wp, png, png_len);
    free(png);
    free(wp);
    return wrote ? 1 : -1;
}

/* ------------------------------------------------------------------------- */
/* native dialogs / shell                                                    */
/* ------------------------------------------------------------------------- */

static wchar_t *wf_build_filter(const uint8_t *filter, uint64_t len) {
    static const wchar_t all_desc[] = L"Todos los archivos";
    static const wchar_t all_pat[] = L"*.*";
    static const wchar_t any_desc[] = L"Archivos";
    wchar_t *raw = NULL;
    if (filter && len > 0) raw = wf_w_from_utf8(filter, len);
    if (!raw || raw[0] == 0) {
        free(raw);
        size_t total = (sizeof(all_desc) / sizeof(wchar_t)) + (sizeof(all_pat) / sizeof(wchar_t)) + 2u;
        wchar_t *out = (wchar_t *)calloc(total, sizeof(wchar_t));
        if (!out) return NULL;
        wchar_t *p = out;
        wcscpy(p, all_desc);
        p += wcslen(p) + 1;
        wcscpy(p, all_pat);
        return out;
    }
    size_t rawlen = wcslen(raw);
    size_t total = (sizeof(any_desc) / sizeof(wchar_t)) + rawlen +
                   (sizeof(all_desc) / sizeof(wchar_t)) + (sizeof(all_pat) / sizeof(wchar_t)) + 6u;
    wchar_t *out = (wchar_t *)calloc(total, sizeof(wchar_t));
    if (!out) { free(raw); return NULL; }
    wchar_t *p = out;
    wcscpy(p, any_desc);
    p += wcslen(p) + 1;
    wcscpy(p, raw);
    p += wcslen(p) + 1;
    wcscpy(p, all_desc);
    p += wcslen(p) + 1;
    wcscpy(p, all_pat);
    free(raw);
    return out;
}

int32_t wf_win_open_file_dialog(const uint8_t *title, uint64_t tlen,
                                const uint8_t *filter, uint64_t flen,
                                uint8_t *out, uint64_t cap) {
    wchar_t *wt = (title && tlen) ? wf_w_from_utf8(title, tlen) : NULL;
    wchar_t *wf = wf_build_filter(filter, flen);
    wchar_t *file = (wchar_t *)calloc(32768, sizeof(wchar_t));
    if (!wf || !file) { free(wt); free(wf); free(file); return -1; }
    OPENFILENAMEW ofn;
    memset(&ofn, 0, sizeof(ofn));
    ofn.lStructSize = sizeof(ofn);
    ofn.hwndOwner = GetActiveWindow();
    ofn.lpstrFilter = wf;
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = file;
    ofn.nMaxFile = 32768;
    ofn.lpstrTitle = (wt && wt[0]) ? wt : NULL;
    ofn.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    BOOL ok = GetOpenFileNameW(&ofn);
    int32_t result = 0;
    if (!ok) {
        result = CommDlgExtendedError() ? -1 : 0;
    } else {
        int n = wf_utf8_from_w(file, -1, out, cap);
        result = n > 0 ? n : (n == -2 ? -2 : -1);
    }
    free(wt); free(wf); free(file);
    return result;
}

int32_t wf_win_save_file_dialog(const uint8_t *title, uint64_t tlen,
                                const uint8_t *default_name, uint64_t nlen,
                                const uint8_t *filter, uint64_t flen,
                                uint8_t *out, uint64_t cap) {
    wchar_t *wt = (title && tlen) ? wf_w_from_utf8(title, tlen) : NULL;
    wchar_t *wn = (default_name && nlen) ? wf_w_from_utf8(default_name, nlen) : NULL;
    wchar_t *wf = wf_build_filter(filter, flen);
    wchar_t *file = (wchar_t *)calloc(32768, sizeof(wchar_t));
    if (!wf || !file) { free(wt); free(wn); free(wf); free(file); return -1; }
    if (wn) lstrcpynW(file, wn, 32767);
    wchar_t defext[16];
    defext[0] = 0;
    if (wf && wf[0]) {
        const wchar_t *pat = wf + wcslen(wf) + 1;
        const wchar_t *dot = wcschr(pat, L'.');
        if (dot && dot[1] && dot[1] != L'*') {
            int i = 0;
            dot++;
            while (*dot && *dot != L';' && *dot != L' ' && i < 15) defext[i++] = *dot++;
            defext[i] = 0;
        }
    }
    OPENFILENAMEW ofn;
    memset(&ofn, 0, sizeof(ofn));
    ofn.lStructSize = sizeof(ofn);
    ofn.hwndOwner = GetActiveWindow();
    ofn.lpstrFilter = wf;
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = file;
    ofn.nMaxFile = 32768;
    ofn.lpstrTitle = (wt && wt[0]) ? wt : NULL;
    if (defext[0]) ofn.lpstrDefExt = defext;
    ofn.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    BOOL ok = GetSaveFileNameW(&ofn);
    int32_t result = 0;
    if (!ok) {
        result = CommDlgExtendedError() ? -1 : 0;
    } else {
        int n = wf_utf8_from_w(file, -1, out, cap);
        result = n > 0 ? n : (n == -2 ? -2 : -1);
    }
    free(wt); free(wn); free(wf); free(file);
    return result;
}

int32_t wf_win_open_url(const uint8_t *url, uint64_t len) {
    if (!url || len == 0) return 0;
    wchar_t *w = wf_w_from_utf8(url, len);
    if (!w) return 0;
    INT_PTR r = (INT_PTR)ShellExecuteW(NULL, L"open", w, NULL, NULL, SW_SHOWNORMAL);
    free(w);
    return r > 32 ? 1 : 0;
}

int32_t wf_win_reveal_file(const uint8_t *path, uint64_t len) {
    if (!path || len == 0) return 0;
    wchar_t *w = wf_w_from_utf8(path, len);
    if (!w) return 0;
    size_t need = wcslen(w) + 32u;
    wchar_t *args = (wchar_t *)malloc(need * sizeof(wchar_t));
    if (!args) { free(w); return 0; }
    args[0] = 0;
    wcscat(args, L"/select,\"");
    wcscat(args, w);
    wcscat(args, L"\"");
    INT_PTR r = (INT_PTR)ShellExecuteW(NULL, L"open", L"explorer.exe", args, NULL, SW_SHOWNORMAL);
    free(args);
    free(w);
    return r > 32 ? 1 : 0;
}

/* ------------------------------------------------------------------------- */
/* tray balloon, local UTC offset, taskbar flash                             */
/* ------------------------------------------------------------------------- */

static HWND g_notify_hwnd = NULL;
static int g_tray_added = 0;

static LRESULT CALLBACK wf_notify_wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static HWND wf_notify_ensure_window(void) {
    if (g_notify_hwnd) return g_notify_hwnd;
    static const wchar_t cls[] = L"WhatfastNotifyWindow";
    HINSTANCE inst = GetModuleHandleW(NULL);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof(wc));
    if (!GetClassInfoW(inst, cls, &wc)) {
        wc.lpfnWndProc = wf_notify_wndproc;
        wc.hInstance = inst;
        wc.lpszClassName = cls;
        RegisterClassW(&wc);
    }
    g_notify_hwnd = CreateWindowExW(0, cls, L"Whatfast", WS_OVERLAPPED,
                                    0, 0, 0, 0, NULL, NULL, inst, NULL);
    return g_notify_hwnd;
}

int32_t wf_win_notify_balloon(const uint8_t *title, uint64_t tlen,
                              const uint8_t *body, uint64_t blen) {
    HWND hwnd = wf_notify_ensure_window();
    if (!hwnd) return 0;
    wchar_t *wt = (title && tlen) ? wf_w_from_utf8(title, tlen) : NULL;
    wchar_t *wb = (body && blen) ? wf_w_from_utf8(body, blen) : NULL;
    NOTIFYICONDATAW nid;
    memset(&nid, 0, sizeof(nid));
    nid.cbSize = sizeof(nid);
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_APP + 1;
    nid.hIcon = LoadIconW(NULL, MAKEINTRESOURCEW(32512));
    lstrcpynW(nid.szTip, L"Whatfast", (int)(sizeof(nid.szTip) / sizeof(wchar_t)));
    if (!g_tray_added) {
        if (Shell_NotifyIconW(NIM_ADD, &nid)) g_tray_added = 1;
    }
    NOTIFYICONDATAW info = nid;
    info.uFlags = NIF_INFO;
    lstrcpynW(info.szInfoTitle, wt ? wt : L"Whatfast",
              (int)(sizeof(info.szInfoTitle) / sizeof(wchar_t)));
    lstrcpynW(info.szInfo, wb ? wb : L"",
              (int)(sizeof(info.szInfo) / sizeof(wchar_t)));
    info.dwInfoFlags = NIIF_INFO;
    info.uTimeout = 5000;
    BOOL ok = Shell_NotifyIconW(NIM_MODIFY, &info);
    free(wt);
    free(wb);
    MSG msg;
    while (PeekMessageW(&msg, hwnd, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    return ok ? 1 : 0;
}

static SRWLOCK g_tz_lock = SRWLOCK_INIT;
typedef struct {
    int64_t bucket;
    int32_t offset;
    int used;
} WfTzEntry;
static WfTzEntry g_tz_cache[1024];

static int32_t wf_compute_tz_offset(int64_t epoch_ms) {
    const int64_t EPOCH_DIFF = 11644473600000LL;
    int64_t ms = epoch_ms + EPOCH_DIFF;
    if (ms < 0) return 0;
    uint64_t ticks = (uint64_t)ms * 10000ULL;
    FILETIME ft;
    ft.dwLowDateTime = (DWORD)(ticks & 0xFFFFFFFFu);
    ft.dwHighDateTime = (DWORD)(ticks >> 32);
    SYSTEMTIME utc;
    if (!FileTimeToSystemTime(&ft, &utc)) return 0;
    SYSTEMTIME local;
    memset(&local, 0, sizeof(local));
    int ok = 0;
    DYNAMIC_TIME_ZONE_INFORMATION dyn;
    memset(&dyn, 0, sizeof(dyn));
    if (GetDynamicTimeZoneInformation(&dyn) != TIME_ZONE_ID_INVALID) {
        TIME_ZONE_INFORMATION zone;
        memset(&zone, 0, sizeof(zone));
        if (GetTimeZoneInformationForYear(utc.wYear, &dyn, &zone)) {
            ok = SystemTimeToTzSpecificLocalTime(&zone, &utc, &local);
        }
    }
    if (!ok) ok = SystemTimeToTzSpecificLocalTime(NULL, &utc, &local);
    if (!ok) return 0;
    FILETIME lft;
    if (!SystemTimeToFileTime(&local, &lft)) return 0;
    uint64_t lticks = ((uint64_t)lft.dwHighDateTime << 32) | (uint64_t)lft.dwLowDateTime;
    int64_t diff = (int64_t)lticks - (int64_t)ticks;
    return (int32_t)(diff / 600000000LL);
}

int32_t wf_win_local_utc_offset_min(int64_t epoch_ms) {
    int64_t bucket = epoch_ms / 3600000LL;
    if (epoch_ms < 0 && epoch_ms % 3600000LL != 0) bucket -= 1;
    AcquireSRWLockShared(&g_tz_lock);
    int32_t found = 0;
    int has = 0;
    for (int i = 0; i < 1024; i++) {
        if (g_tz_cache[i].used && g_tz_cache[i].bucket == bucket) {
            found = g_tz_cache[i].offset;
            has = 1;
            break;
        }
    }
    ReleaseSRWLockShared(&g_tz_lock);
    if (has) return found;
    int32_t offset = wf_compute_tz_offset(epoch_ms);
    AcquireSRWLockExclusive(&g_tz_lock);
    int slot = -1;
    for (int i = 0; i < 1024; i++) {
        if (!g_tz_cache[i].used) { slot = i; break; }
    }
    if (slot < 0) slot = (int)((uint64_t)bucket & 1023u);
    g_tz_cache[slot].bucket = bucket;
    g_tz_cache[slot].offset = offset;
    g_tz_cache[slot].used = 1;
    ReleaseSRWLockExclusive(&g_tz_lock);
    return offset;
}

static int g_flash_count = 0;

static BOOL CALLBACK wf_flash_cb(HWND hwnd, LPARAM lp) {
    (void)lp;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid != GetCurrentProcessId()) return TRUE;
    if (!IsWindowVisible(hwnd)) return TRUE;
    if (GetWindowTextLengthW(hwnd) <= 0) return TRUE;
    FLASHWINFO fi;
    memset(&fi, 0, sizeof(fi));
    fi.cbSize = sizeof(fi);
    fi.hwnd = hwnd;
    fi.dwFlags = FLASHW_ALL | FLASHW_TIMERNOFG;
    fi.uCount = 5;
    fi.dwTimeout = 0;
    FlashWindowEx(&fi);
    g_flash_count++;
    return TRUE;
}

int32_t wf_win_window_flash(void) {
    g_flash_count = 0;
    EnumWindows(wf_flash_cb, 0);
    return g_flash_count;
}

/* ------------------------------------------------------------------------- */
/* WinHTTP GET                                                               */
/* ------------------------------------------------------------------------- */

static char g_http_error[512] = "";

static void wf_http_err(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(g_http_error, sizeof(g_http_error), fmt, ap);
    va_end(ap);
}

typedef struct {
    HINTERNET session;
    HINTERNET connect;
    HINTERNET request;
    DWORD status;
} WfHttp;

static void wf_http_close(WfHttp *h) {
    if (h->request) WinHttpCloseHandle(h->request);
    if (h->connect) WinHttpCloseHandle(h->connect);
    if (h->session) WinHttpCloseHandle(h->session);
    memset(h, 0, sizeof(*h));
}

static int wf_http_open(const uint8_t *url, uint64_t len, int download, WfHttp *h) {
    memset(h, 0, sizeof(*h));
    g_http_error[0] = 0;
    if (!url || len == 0 || len > 8192) { wf_http_err("invalid url"); return -1; }
    wchar_t *wurl = wf_w_from_utf8(url, len);
    if (!wurl) { wf_http_err("invalid url"); return -1; }
    URL_COMPONENTS uc;
    memset(&uc, 0, sizeof(uc));
    uc.dwStructSize = sizeof(uc);
    wchar_t host[512];
    wchar_t path[4096];
    wchar_t extra[4096];
    uc.lpszHostName = host;
    uc.dwHostNameLength = (DWORD)(sizeof(host) / sizeof(wchar_t));
    uc.lpszUrlPath = path;
    uc.dwUrlPathLength = (DWORD)(sizeof(path) / sizeof(wchar_t));
    uc.lpszExtraInfo = extra;
    uc.dwExtraInfoLength = (DWORD)(sizeof(extra) / sizeof(wchar_t));
    if (!WinHttpCrackUrl(wurl, (DWORD)wcslen(wurl), 0, &uc)) {
        free(wurl);
        wf_http_err("invalid url");
        return -1;
    }
    free(wurl);
    int secure = uc.nScheme == INTERNET_SCHEME_HTTPS;
    if (uc.nScheme != INTERNET_SCHEME_HTTP && uc.nScheme != INTERNET_SCHEME_HTTPS) {
        wf_http_err("unsupported url scheme");
        return -1;
    }
    h->session = WinHttpOpen(L"Whatfast/0.2.32", WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                             WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!h->session) { wf_http_err("winhttp open failed (%lu)", GetLastError()); return -1; }
    DWORD protos = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2;
#ifdef WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3
    protos |= WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
#endif
    WinHttpSetOption(h->session, WINHTTP_OPTION_SECURE_PROTOCOLS, &protos, sizeof(protos));
    DWORD redir = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
    WinHttpSetOption(h->session, WINHTTP_OPTION_REDIRECT_POLICY, &redir, sizeof(redir));
    if (download) WinHttpSetTimeouts(h->session, 30000, 30000, 60000, 300000);
    else WinHttpSetTimeouts(h->session, 10000, 10000, 20000, 60000);
    h->connect = WinHttpConnect(h->session, host, uc.nPort, 0);
    if (!h->connect) { wf_http_err("connect failed (%lu)", GetLastError()); wf_http_close(h); return -1; }
    wchar_t full[8200];
    full[0] = 0;
    if (!path[0]) wcscat(full, L"/");
    lstrcpynW(full, path[0] ? path : L"/", 8192);
    if (extra[0]) lstrcatW(full, extra);
    DWORD flags = secure ? WINHTTP_FLAG_SECURE : 0;
    h->request = WinHttpOpenRequest(h->connect, L"GET", full, NULL, WINHTTP_NO_REFERER,
                                    WINHTTP_DEFAULT_ACCEPT_TYPES, flags);
    if (!h->request) { wf_http_err("request failed (%lu)", GetLastError()); wf_http_close(h); return -1; }
    if (!WinHttpSendRequest(h->request, WINHTTP_NO_ADDITIONAL_HEADERS, 0,
                            WINHTTP_NO_REQUEST_DATA, 0, 0, 0) ||
        !WinHttpReceiveResponse(h->request, NULL)) {
        wf_http_err("http request failed (%lu)", GetLastError());
        wf_http_close(h);
        return -1;
    }
    DWORD status = 0, slen = sizeof(status);
    if (!WinHttpQueryHeaders(h->request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                             WINHTTP_HEADER_NAME_BY_INDEX, &status, &slen, WINHTTP_NO_HEADER_INDEX)) {
        wf_http_err("status query failed (%lu)", GetLastError());
        wf_http_close(h);
        return -1;
    }
    h->status = status;
    if (status < 200 || status >= 300) {
        wf_http_err("HTTP %lu", (unsigned long)status);
        wf_http_close(h);
        return -2;
    }
    return 0;
}

int32_t wf_win_http_get(const uint8_t *url, uint64_t ulen, uint8_t *out, uint64_t cap) {
    WfHttp h;
    int rc = wf_http_open(url, ulen, 0, &h);
    if (rc != 0) return rc;
    if (!out && cap > 0) { wf_http_close(&h); wf_http_err("invalid buffer"); return -1; }
    uint64_t total = 0;
    int32_t result = 0;
    uint8_t chunk[16384];
    for (;;) {
        DWORD avail = 0;
        if (!WinHttpQueryDataAvailable(h.request, &avail)) {
            wf_http_err("read failed (%lu)", GetLastError());
            result = -1;
            break;
        }
        if (avail == 0) { result = (int32_t)total; break; }
        DWORD want = avail > (DWORD)sizeof(chunk) ? (DWORD)sizeof(chunk) : avail;
        DWORD got = 0;
        if (!WinHttpReadData(h.request, chunk, want, &got)) {
            wf_http_err("read failed (%lu)", GetLastError());
            result = -1;
            break;
        }
        if (got == 0) { result = (int32_t)total; break; }
        if (total + (uint64_t)got > cap) {
            wf_http_err("response too large");
            result = -3;
            break;
        }
        if (out) memcpy(out + total, chunk, got);
        total += (uint64_t)got;
    }
    wf_http_close(&h);
    return result;
}

int32_t wf_win_http_to_file(const uint8_t *url, uint64_t ulen,
                            const uint8_t *path, uint64_t plen, int64_t max_bytes) {
    if (!path || plen == 0) return -1;
    if (max_bytes <= 0) max_bytes = 256ll * 1024ll * 1024ll;
    WfHttp h;
    int rc = wf_http_open(url, ulen, 1, &h);
    if (rc != 0) return rc;
    wchar_t *wp = wf_w_from_utf8(path, plen);
    if (!wp) { wf_http_close(&h); wf_http_err("invalid path"); return -1; }
    HANDLE f = CreateFileW(wp, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (f == INVALID_HANDLE_VALUE) {
        wf_http_err("cannot create file (%lu)", GetLastError());
        free(wp);
        wf_http_close(&h);
        return -1;
    }
    uint64_t total = 0;
    int32_t result = 0;
    uint8_t chunk[65536];
    for (;;) {
        DWORD avail = 0;
        if (!WinHttpQueryDataAvailable(h.request, &avail)) {
            wf_http_err("read failed (%lu)", GetLastError());
            result = -1;
            break;
        }
        if (avail == 0) { result = (int32_t)total; break; }
        DWORD want = avail > (DWORD)sizeof(chunk) ? (DWORD)sizeof(chunk) : avail;
        DWORD got = 0;
        if (!WinHttpReadData(h.request, chunk, want, &got)) {
            wf_http_err("read failed (%lu)", GetLastError());
            result = -1;
            break;
        }
        if (got == 0) { result = (int32_t)total; break; }
        if (total + (uint64_t)got > (uint64_t)max_bytes) {
            wf_http_err("file too large");
            result = -3;
            break;
        }
        size_t off = 0;
        while (off < got) {
            DWORD wrote = 0;
            if (!WriteFile(f, chunk + off, got - (DWORD)off, &wrote, NULL) || wrote == 0) {
                wf_http_err("write failed (%lu)", GetLastError());
                result = -1;
                break;
            }
            off += wrote;
        }
        if (result < 0) break;
        total += (uint64_t)got;
    }
    CloseHandle(f);
    if (result < 0) DeleteFileW(wp);
    free(wp);
    wf_http_close(&h);
    return result;
}

int32_t wf_win_http_last_error(uint8_t *out, uint64_t cap) {
    size_t n = strlen(g_http_error);
    if (n == 0) return 0;
    if (!out || n > cap) return -2;
    memcpy(out, g_http_error, n);
    return (int32_t)n;
}

/* ------------------------------------------------------------------------- */
/* simple WAV playback via winmm PlaySound                                   */
/* ------------------------------------------------------------------------- */

int32_t wf_win_play_sound(const uint8_t *path, uint64_t len, int32_t mode) {
    /* mode: 0 sync, 1 async, 2 stop */
    if (mode == 2) {
        PlaySoundW(NULL, NULL, 0);
        return 1;
    }
    if (!path || len == 0) return 0;
    wchar_t *w = wf_w_from_utf8(path, len);
    if (!w) return 0;
    DWORD flags = SND_FILENAME | SND_NODEFAULT | (mode == 1 ? SND_ASYNC : 0u);
    BOOL ok = PlaySoundW(w, NULL, flags);
    free(w);
    return ok ? 1 : 0;
}

/* ------------------------------------------------------------------------- */
/* deeplink protocol registration in HKCU\Software\Classes                  */
/* ------------------------------------------------------------------------- */

static int wf_reg_set(const wchar_t *key, const wchar_t *name_opt,
                      const char *data_utf8, size_t data_len) {
    HKEY h = NULL;
    LONG st = RegCreateKeyExW(HKEY_CURRENT_USER, key, 0, NULL, 0,
                              KEY_SET_VALUE, NULL, &h, NULL);
    if (st != ERROR_SUCCESS) return 0;
    wchar_t *wd = wf_w_from_utf8((const uint8_t *)data_utf8, (uint64_t)data_len);
    if (!wd) { RegCloseKey(h); return 0; }
    size_t nlen = name_opt ? wcslen(name_opt) : 0;
    wchar_t *wn = name_opt ? (wchar_t *)malloc((nlen + 1u) * sizeof(wchar_t)) : NULL;
    if (name_opt && !wn) { free(wd); RegCloseKey(h); return 0; }
    if (wn) wcscpy(wn, name_opt);
    DWORD bytes = (DWORD)((wcslen(wd) + 1u) * sizeof(wchar_t));
    st = RegSetValueExW(h, wn, 0, REG_SZ, (const BYTE *)wd, bytes);
    free(wd);
    free(wn);
    RegCloseKey(h);
    return st == ERROR_SUCCESS ? 1 : 0;
}

static int wf_reg_get_utf8(const wchar_t *key, const wchar_t *name_opt,
                           char *out, size_t cap) {
    HKEY h = NULL;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, key, 0, KEY_QUERY_VALUE, &h) != ERROR_SUCCESS) {
        if (cap) out[0] = 0;
        return 0;
    }
    wchar_t buf[4096];
    DWORD type = 0;
    DWORD bytes = (DWORD)(sizeof(buf));
    LONG st = RegQueryValueExW(h, name_opt, NULL, &type, (LPBYTE)buf, &bytes);
    RegCloseKey(h);
    if (st != ERROR_SUCCESS || type != REG_SZ || bytes == 0) {
        if (cap) out[0] = 0;
        return 0;
    }
    size_t units = (size_t)bytes / sizeof(wchar_t);
    if (units > 0 && buf[units - 1] == 0) units--;
    buf[units] = 0;
    if (units == 0) { if (cap) out[0] = 0; return 1; }
    int n = wf_utf8_from_w(buf, (int)units, (uint8_t *)out, cap);
    if (n < 0) { if (cap) out[0] = 0; return 0; }
    return 1;
}

int32_t wf_win_register_scheme(const uint8_t *exe, uint64_t len) {
    if (!exe || len == 0 || len > 4096) return 0;
    char exe_utf8[4200];
    memcpy(exe_utf8, exe, (size_t)len);
    exe_utf8[len] = 0;
    wchar_t *wexe = wf_w_from_utf8(exe, len);
    if (!wexe) return 0;

    char command[4300];
    snprintf(command, sizeof(command), "\"%s\" \"%%1\"", exe_utf8);
    char icon[4300];
    snprintf(icon, sizeof(icon), "%s,0", exe_utf8);

    static const wchar_t *keys[2] = {
        L"Software\\Classes\\whatfast",
        L"Software\\Classes\\whatsapp",
    };
    for (int k = 0; k < 2; k++) {
        wchar_t cmdkey[256];
        swprintf(cmdkey, 256, L"%ls\\shell\\open\\command", keys[k]);
        char existing[4300];
        if (wf_reg_get_utf8(cmdkey, NULL, existing, sizeof(existing)) &&
            strcmp(existing, command) == 0) {
            continue;
        }
        wf_reg_set(keys[k], NULL, "URL:WhatsApp protocol", 21);
        wf_reg_set(keys[k], L"URL Protocol", "", 0);
        wchar_t iconkey[256];
        swprintf(iconkey, 256, L"%ls\\DefaultIcon", keys[k]);
        wf_reg_set(iconkey, NULL, icon, strlen(icon));
        wf_reg_set(cmdkey, NULL, command, strlen(command));
    }

    static const char cap_desc[] = "Los mensajes de WhatsApp en una ventana nativa.";
    static const char cap_key[] = "Software\\Whatfast\\Capabilities";
    wchar_t cap_key_w[64];
    MultiByteToWideChar(CP_UTF8, 0, cap_key, -1, cap_key_w, 64);
    wf_reg_set(cap_key_w, L"ApplicationName", "Whatfast", 8);
    wf_reg_set(cap_key_w, L"ApplicationDescription", cap_desc, sizeof(cap_desc) - 1u);
    wchar_t cap_name[128];
    swprintf(cap_name, 128, L"%ls\\URLAssociations", cap_key_w);
    wf_reg_set(cap_name, L"whatsapp", "whatfast", 8);
    wf_reg_set(L"Software\\RegisteredApplications", L"Whatfast", cap_key, strlen(cap_key));
    wf_reg_set(L"Software\\Classes\\whatsapp\\OpenWithProgids", L"whatfast", "", 0);

    free(wexe);
    return 1;
}

#else /* !_WIN32 */

/* Safe stubs so non-Windows hosts type-check and link the package. */
uint32_t wf_win_current_pid(void) { return 0; }
int32_t wf_win_proc_spawn(const uint8_t *e, uint64_t el, const uint8_t *a, uint64_t al, const uint8_t *c, uint64_t cl) { (void)e;(void)el;(void)a;(void)al;(void)c;(void)cl; return -1; }
int32_t wf_win_proc_write(int32_t id, const uint8_t *b, uint64_t l) { (void)id;(void)b;(void)l; return -2; }
int32_t wf_win_proc_read(int32_t id, uint8_t *o, uint64_t c) { (void)id;(void)o;(void)c; return -1; }
int32_t wf_win_proc_read_err(int32_t id, uint8_t *o, uint64_t c) { (void)id;(void)o;(void)c; return -1; }
int32_t wf_win_proc_alive(int32_t id) { (void)id; return 0; }
int32_t wf_win_proc_exit_code(int32_t id) { (void)id; return -1; }
int32_t wf_win_proc_kill(int32_t id) { (void)id; return 0; }
int32_t wf_win_proc_close(int32_t id) { (void)id; return 0; }
int32_t wf_win_pipe_connect(const uint8_t *n, uint64_t l, int32_t t) { (void)n;(void)l;(void)t; return -1; }
int32_t wf_win_pipe_read(int32_t id, uint8_t *o, uint64_t c) { (void)id;(void)o;(void)c; return -1; }
int32_t wf_win_pipe_write(int32_t id, const uint8_t *b, uint64_t l) { (void)id;(void)b;(void)l; return -1; }
int32_t wf_win_pipe_close(int32_t id) { (void)id; return 0; }
int32_t wf_win_kill_stray_backends(void) { return 0; }
int32_t wf_win_instance_lock(const uint8_t *p, uint64_t l) { (void)p;(void)l; return -1; }
int32_t wf_win_instance_release(const uint8_t *p, uint64_t l) { (void)p;(void)l; return 0; }
int32_t wf_win_instance_is_running(const uint8_t *p, uint64_t l) { (void)p;(void)l; return 0; }
int32_t wf_win_show_running_instance(const uint8_t *p, uint64_t l) { (void)p;(void)l; return 0; }
int32_t wf_win_clipboard_set_text(const uint8_t *t, uint64_t l) { (void)t;(void)l; return 0; }
int32_t wf_win_clipboard_get_text(uint8_t *o, uint64_t c) { (void)o;(void)c; return -1; }
int32_t wf_win_clipboard_has_image(void) { return 0; }
int32_t wf_win_clipboard_save_png(const uint8_t *p, uint64_t l) { (void)p;(void)l; return -1; }
int32_t wf_win_open_file_dialog(const uint8_t *t, uint64_t tl, const uint8_t *f, uint64_t fl, uint8_t *o, uint64_t c) { (void)t;(void)tl;(void)f;(void)fl;(void)o;(void)c; return 0; }
int32_t wf_win_save_file_dialog(const uint8_t *t, uint64_t tl, const uint8_t *n, uint64_t nl, const uint8_t *f, uint64_t fl, uint8_t *o, uint64_t c) { (void)t;(void)tl;(void)n;(void)nl;(void)f;(void)fl;(void)o;(void)c; return 0; }
int32_t wf_win_open_url(const uint8_t *u, uint64_t l) { (void)u;(void)l; return 0; }
int32_t wf_win_reveal_file(const uint8_t *p, uint64_t l) { (void)p;(void)l; return 0; }
int32_t wf_win_notify_balloon(const uint8_t *t, uint64_t tl, const uint8_t *b, uint64_t bl) { (void)t;(void)tl;(void)b;(void)bl; return 0; }
int32_t wf_win_local_utc_offset_min(int64_t ms) { (void)ms; return 0; }
int32_t wf_win_window_flash(void) { return 0; }
int32_t wf_win_http_get(const uint8_t *u, uint64_t ul, uint8_t *o, uint64_t c) { (void)u;(void)ul;(void)o;(void)c; return -1; }
int32_t wf_win_http_to_file(const uint8_t *u, uint64_t ul, const uint8_t *p, uint64_t pl, int64_t m) { (void)u;(void)ul;(void)p;(void)pl;(void)m; return -1; }
int32_t wf_win_http_last_error(uint8_t *o, uint64_t c) { (void)o;(void)c; return 0; }
int32_t wf_win_play_sound(const uint8_t *p, uint64_t l, int32_t m) { (void)p;(void)l;(void)m; return 0; }
int32_t wf_win_register_scheme(const uint8_t *e, uint64_t l) { (void)e;(void)l; return 0; }

#endif
