/* SPDX-License-Identifier: GPL-3.0-only */
#include <windows.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <stdbool.h>
typedef struct {void *device; bool morton64; uint8_t reserved[15];} Builder;
typedef struct {uint32_t type,flags,count,layout; const void *geometry;} Inputs;
typedef struct {uint64_t transform; uint32_t index_format,vertex_format,index_count,vertex_count; uint64_t index_buffer,vertex_buffer,stride;} Triangles;
typedef struct {uint32_t type,flags; Triangles triangles;} Geometry;
typedef struct {uint64_t result,scratch,update;} Sizes;
typedef HRESULT (WINAPI *Prebuild)(void *,UINT,uint64_t,UINT,UINT,uint64_t *);
typedef ULONG (WINAPI *Ref)(void *);
_Static_assert(sizeof(Builder)==24 && sizeof(Inputs)==24 && sizeof(Geometry)==56 && sizeof(Sizes)==24,"Xbox x64 BVH ABI");
static Prebuild bridge(void){HMODULE m=GetModuleHandleW(L"d3d12_xs.dll");return m?(Prebuild)(void*)GetProcAddress(m,"WhNativeBvhPrebuild"):NULL;}
static ULONG ref(void *obj,unsigned slot){void **vt=*(void ***)obj;return ((Ref)vt[slot])(obj);}
static void reject(const char *op){fprintf(stderr,"V07 BVH_UNSUPPORTED operation=%s\n",op);fflush(stderr);RaiseException(0xe0010701,EXCEPTION_NONCONTINUABLE,0,NULL);}
Builder *WINAPI tuxbox_bvh_construct(Builder *self,void *device,bool driver_only){
    if(!self||!device){reject("constructor_arguments");return NULL;}
    Prebuild p=bridge();uint64_t sizes[2]={0};
    if(!p||FAILED(p(device,1,12,6,1,sizes))||!sizes[0]||!sizes[1]){reject("native_backend_unavailable");return NULL;}
    memset(self,0,sizeof(*self));ref(device,1);self->device=device;
    fprintf(stderr,"V07 BVH_CONSTRUCT backend=native-vulkan driver_only=%u\n",(unsigned)driver_only);fflush(stderr);return self;
}
void WINAPI tuxbox_bvh_destroy(Builder *self){if(self&&self->device){void *device=self->device;self->device=NULL;ref(device,2);}}
void WINAPI tuxbox_bvh_morton(Builder *self,bool enabled){if(self)self->morton64=enabled;fprintf(stderr,"V07 BVH_MORTON requested=%u driver_owned=1\n",(unsigned)enabled);}
void WINAPI tuxbox_bvh_prebuild(const Builder *self,const Inputs *in,const uint64_t *stream,Sizes *out){
    if(!out){reject("prebuild_output");return;}memset(out,0,sizeof(*out));
    if(!self||!self->device||!in){fprintf(stderr,"V07 BVH_PREBUILD_REJECT reason=arguments\n");return;}
    fprintf(stderr,"V07 BVH_PREBUILD_REQUEST type=%u flags=%u count=%u layout=%u stream=%u\n",in->type,in->flags,in->count,in->layout,(unsigned)(stream!=NULL));fflush(stderr);
    if((stream&&*stream)||in->type!=1||in->count!=1||in->layout!=0||!in->geometry){fprintf(stderr,"V07 BVH_PREBUILD_REJECT reason=input_profile\n");return;}
    const Geometry *g=(const Geometry*)in->geometry;const Triangles *v=&g->triangles;
    fprintf(stderr,"V07 BVH_GEOMETRY type=%u flags=%u vertex_format=%u index_format=%u vertices=%u indices=%u stride=%llu transform=%u\n",g->type,g->flags,v->vertex_format,v->index_format,v->vertex_count,v->index_count,(unsigned long long)v->stride,(unsigned)(v->transform!=0));fflush(stderr);
    if(g->type!=0||g->flags>1||v->transform||v->index_format||v->index_count||v->index_buffer||v->vertex_format!=6||!v->vertex_count||v->vertex_count%3){fprintf(stderr,"V07 BVH_PREBUILD_REJECT reason=geometry_profile\n");return;}
    Prebuild p=bridge();uint64_t sizes[2]={0};HRESULT hr=p?p(self->device,v->vertex_count/3,v->stride,in->flags,g->flags,sizes):E_NOTIMPL;
    if(FAILED(hr)||!sizes[0]||!sizes[1]){fprintf(stderr,"V07 BVH_PREBUILD_REJECT hr=%08lx\n",(unsigned long)(uint32_t)hr);return;}
    out->result=sizes[0];out->scratch=sizes[1];
    fprintf(stderr,"V07 BVH_PREBUILD_OK result=%llu scratch=%llu update=0\n",(unsigned long long)out->result,(unsigned long long)out->scratch);fflush(stderr);
}
/* Recording APIs are deliberately fail-closed until guest VA translation and
 * command-list ordering are implemented. They cannot fabricate GPU results. */
void WINAPI tuxbox_bvh_build(Builder *self,void *list,const void *desc,UINT count,const void *post){(void)self;(void)list;(void)desc;(void)count;(void)post;reject("build_recording");}
void WINAPI tuxbox_bvh_batch(Builder *self,void *list,UINT count,const void *entries){(void)self;(void)list;(void)entries;if(count)reject("batch_recording");}
void WINAPI tuxbox_bvh_copy(Builder *self,void *list,uint64_t dst,uint64_t src,UINT mode){(void)self;(void)list;(void)dst;(void)src;(void)mode;reject("copy_recording");}
HRESULT WINAPI tuxbox_bvh_rehydrate2(Builder *self,void *list,UINT count,const void *builds,const uint64_t *addresses){(void)self;(void)list;(void)builds;(void)addresses;if(count)fprintf(stderr,"V07 BVH_UNSUPPORTED operation=cooked_rehydration count=%u\n",count);return count?E_NOTIMPL:S_OK;}
HRESULT WINAPI tuxbox_bvh_rehydrate(Builder *self,void *list,UINT count,const void *builds){return tuxbox_bvh_rehydrate2(self,list,count,builds,NULL);}
