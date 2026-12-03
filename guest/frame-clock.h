/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_FRAME_CLOCK_H
#define WH_FRAME_CLOCK_H
#include <windows.h>
#include <stdint.h>
#include <string.h>

/* Zero-initialized with the device. An issued origin occupies a slot until
 * the host accepts its presentation or a newer token supersedes it. */
typedef struct {
    SRWLOCK lock;
    CONDITION_VARIABLE changed;
    UINT interval, period, count;
    BOOL flip;
    uint64_t origin, last_token, pending, issued[4], last_displayed, first_token;
} WhFrameClock;

static uint64_t frame_time_us(void){
    LARGE_INTEGER ticks, rate;
    QueryPerformanceCounter(&ticks);
    QueryPerformanceFrequency(&rate);
    return (uint64_t)(ticks.QuadPart / rate.QuadPart) * 1000000 +
           (uint64_t)(ticks.QuadPart % rate.QuadPart) * 1000000 / rate.QuadPart;
}

static HRESULT frame_interval(WhFrameClock *c, void *output, UINT us, UINT period, UINT flags){
    if (output || flags) return E_NOTIMPL;
    if (period < 1 || period > 4) return E_INVALIDARG;
    if ((us >= 8333 && us <= 8342) || (us >= 25000 && us <= 25025)) return E_NOTIMPL;
    if (!((us >= 16667 && us <= 16683) || (us >= 33333 && us <= 33367) ||
          (us >= 50000 && us <= 50049) || (us >= 66667 && us <= 66734))) return E_INVALIDARG;
    AcquireSRWLockExclusive(&c->lock);
    if (c->interval != us){
        c->origin = c->pending = c->last_displayed = 0;
        c->first_token = c->last_token + 1;
        c->count = 0;
        c->flip = FALSE;
    }
    c->interval = us;
    c->period = period;
    WakeAllConditionVariable(&c->changed);
    ReleaseSRWLockExclusive(&c->lock);
    return S_OK;
}

static HRESULT frame_schedule(WhFrameClock *c, UINT kind, UINT offset, const void *signals, UINT flags){
    HRESULT hr = S_OK;
    AcquireSRWLockExclusive(&c->lock);
    if (offset >= c->interval) hr = E_INVALIDARG;
    else if (kind == 0 && !signals && !flags)
        c->origin = frame_time_us() + c->interval + offset;
    else if (kind == 2 && !c->origin) hr = E_INVALIDARG;
    else if (kind == 2 && flags == 1 && signals) hr = E_INVALIDARG;
    else if (kind == 2 && !offset && !signals && flags <= 1) c->flip = !flags;
    else hr = E_NOTIMPL;
    if (hr == S_OK) WakeAllConditionVariable(&c->changed);
    ReleaseSRWLockExclusive(&c->lock);
    return hr;
}

static uint64_t frame_next_origin(WhFrameClock *c, uint64_t now){
    if (now < c->origin) return c->origin + c->interval;
    return now + c->interval - (now - c->origin) % c->interval;
}

static unsigned frame_index(WhFrameClock *c, uint64_t token){
    unsigned i = 0;
    while (i < c->count && c->issued[i] != token) ++i;
    return i;
}

/* Submission may reference a live origin without consuming it. Zero
 * denotes an unassociated submission in the bounded candidate profile. */
static int frame_submission_token(WhFrameClock *c,uint64_t token){
    if(!token)return 1;
    AcquireSRWLockShared(&c->lock);
    int valid=token>=c->first_token&&token<=c->last_token&&
        (token==c->pending||frame_index(c,token)<c->count);
    ReleaseSRWLockShared(&c->lock);
    return valid;
}
static void frame_presented(WhFrameClock *c, uint64_t token){
    AcquireSRWLockExclusive(&c->lock);
    if (token && c->pending == token){
        c->count = 0;
        c->pending = 0;
        c->last_displayed = token;
        c->origin = frame_next_origin(c, frame_time_us());
    } else {
        unsigned i = frame_index(c, token);
        if (i < c->count){
            c->count -= i + 1;
            memmove(c->issued, c->issued + i + 1, c->count * sizeof(token));
            c->last_displayed = token;
        }
    }
    WakeAllConditionVariable(&c->changed);
    ReleaseSRWLockExclusive(&c->lock);
}

static HRESULT frame_wait(WhFrameClock *c, UINT kind, UINT timeout, const void *objects,
                          UINT flags, uint64_t *token){
    if (!token) return E_INVALIDARG;
    if ((kind != 0 && kind != 2) || objects || (flags && flags != 2)) return E_NOTIMPL;
    uint64_t input;
    memcpy(&input, token, sizeof(input));
    uint64_t deadline = timeout == INFINITE ? UINT64_MAX : frame_time_us() + (uint64_t)timeout * 1000;
    HRESULT hr = E_INVALIDARG;
    AcquireSRWLockExclusive(&c->lock);
    for (;;){
        uint64_t now = frame_time_us(), wake = deadline;
        if (kind == 2){
            if (!input || flags || !c->flip) break;
            if (input >= c->first_token && input <= c->last_displayed){ hr = S_OK; break; }
            if (input != c->pending && frame_index(c, input) == c->count) break;
            if (now >= deadline){ hr = S_FALSE; break; }
        } else {
            if (!c->origin || (input && (flags || input != c->pending)) ||
                (!input && c->pending && !flags)) break;
            BOOL room = c->count < c->period;
            BOOL ready = room && now >= c->origin;
            if (ready || now >= deadline){
                if (ready || flags == 2){
                    uint64_t id = c->pending ? c->pending : ++c->last_token;
                    if (ready){
                        c->pending = 0;
                        c->issued[c->count++] = id;
                        c->origin = frame_next_origin(c, now);
                    } else c->pending = id;
                    memcpy(token, &id, sizeof(id));
                    WakeAllConditionVariable(&c->changed);
                }
                hr = ready ? S_OK : S_FALSE;
                break;
            }
            if (room && c->origin < wake) wake = c->origin;
        }
        DWORD ms = INFINITE;
        if (wake != UINT64_MAX){
            uint64_t delay = (wake - now + 999) / 1000;
            ms = delay >= INFINITE ? INFINITE - 1 : (DWORD)delay;
        }
        if (!SleepConditionVariableSRW(&c->changed, &c->lock, ms, 0)){
            DWORD error = GetLastError();
            if (error != ERROR_TIMEOUT){ hr = HRESULT_FROM_WIN32(error); break; }
        }
    }
    ReleaseSRWLockExclusive(&c->lock);
    return hr;
}
#endif
