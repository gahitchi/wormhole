/* SPDX-License-Identifier: GPL-3.0-only
 * Independent PE fixture using the public D3D12 C header, not Xbox binaries.
 * x64 layout is checked by the Windows cross-compiler. All buffers zeroed
 * before writing, including padding. File transport only; no D3D12 call.
 */
#include <windows.h>
#include <d3d12.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
_Static_assert(sizeof(D3D12_HEAP_DESC)==48,"heap layout");
_Static_assert(offsetof(D3D12_HEAP_DESC,Alignment)==32,"heap alignment");
_Static_assert(offsetof(D3D12_HEAP_DESC,Flags)==40,"heap flags");
_Static_assert(sizeof(D3D12_RESOURCE_DESC)==56,"resource layout");
_Static_assert(offsetof(D3D12_RESOURCE_DESC,Width)==16,"resource width");
_Static_assert(offsetof(D3D12_RESOURCE_DESC,Flags)==48,"resource flags");

struct event { uint32_t op,id,owner,parent,state,reserved; uint64_t offset; unsigned char desc[56]; };
_Static_assert(sizeof(struct event)==88,"event layout");
static struct event make_event(uint32_t op,uint32_t id,uint32_t parent,uint64_t offset){
    struct event e;
    memset(&e,0,sizeof(e));e.op=op;e.id=id;e.owner=1;e.parent=parent;e.offset=offset;return e;
}
int main(int argc,char **argv){
    if(argc!=2)return 2;
    D3D12_HEAP_DESC h;memset(&h,0,sizeof(h));
    h.SizeInBytes=131072;h.Properties.Type=D3D12_HEAP_TYPE_DEFAULT;
    h.Properties.CreationNodeMask=1;h.Properties.VisibleNodeMask=1;h.Flags=D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS;
    D3D12_RESOURCE_DESC b;memset(&b,0,sizeof(b));
    b.Dimension=D3D12_RESOURCE_DIMENSION_BUFFER;b.Width=128;b.Height=1;b.DepthOrArraySize=1;b.MipLevels=1;
    b.SampleDesc.Count=1;b.Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR;b.Flags=D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    struct event events[4];
    events[0]=make_event(1,1,0,0);memcpy(events[0].desc,&h,sizeof(h));
    events[1]=make_event(2,2,1,0);memcpy(events[1].desc,&b,sizeof(b));
    events[2]=make_event(2,3,1,65536);memcpy(events[2].desc,&b,sizeof(b));
    events[3]=make_event(3,1,0,0);
    uint32_t cmd[][8]={
        {15,2,16,32,0xfffffffcu,0,0,0},{14,2,16,3,32,32,7,0},
        {12,3,0,128,0x80008500u,0xbf810000u,0,0},
        {20,2,0,128,0,0,0,0},{20,3,0,128,0,0,0,0}
    };
    uint32_t header[]={0x57484252u,1,4,5};
    FILE *f=fopen(argv[1],"wb");if(!f)return 3;
    int ok=fwrite(header,sizeof(header),1,f)==1 && fwrite(events,sizeof(events),1,f)==1 && fwrite(cmd,sizeof(cmd),1,f)==1;
    if (fclose(f) != 0) {
        ok = 0;
    }
    return ok ? 0 : 4;
}
