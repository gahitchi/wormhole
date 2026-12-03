#include <windows.h>
#include <stdint.h>
static volatile LONG calls;
__declspec(dllexport) void WINAPI TuxBoxSetBackingInvalidationCallback(void (WINAPI *cb)(uint64_t,uint64_t)){
    (void)cb;InterlockedIncrement(&calls);
}
__declspec(dllexport) LONG WINAPI WhMockSubscriptionCount(void){return calls;}
