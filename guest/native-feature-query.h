/* SPDX-License-Identifier: GPL-3.0-only */
#ifndef WH_NATIVE_FEATURE_QUERY_H
#define WH_NATIVE_FEATURE_QUERY_H
#include <stdint.h>
#include <string.h>
#include "native-copy-footprint.h"
enum wh_feature_result { WH_FEATURE_INVALID=-1,WH_FEATURE_UNSUPPORTED=-2,WH_FEATURE_LOCAL=0,WH_FEATURE_HOST=1 };
struct wh_feature_request { uint32_t format,samples,output_offset,output_bytes; };
/* Reviewed Scarlett record prefixes. Larger caller storage is preserved.
 * No global D3D12 conformance tiers are claimed by this partial provider. */
static inline int wh_feature_prepare(uint32_t feature,void *data,uint32_t size,
    struct wh_feature_request *request){
    uint32_t minimum;
    switch(feature){
    case 3:minimum=12;break; /* format support */
    case 4:minimum=16;break; /* multisample quality */
    case 5:minimum=8;break; /* plane count */
    case 12:minimum=4;break; /* root signature */
    case 27:minimum=12;break; /* options5 */
    case 32:minimum=8;break; /* options7 */
    default:return WH_FEATURE_UNSUPPORTED;
    }
    if(!data||size<minimum||!request)return WH_FEATURE_INVALID;
    unsigned char *b=data;
    uint32_t words[3]={0};
    switch(feature){
    case 3:
        memcpy(words,b,4);
        if(words[0]>191)return WH_FEATURE_INVALID;
        *request=(struct wh_feature_request){words[0],1,4,8};
        return WH_FEATURE_HOST;
    case 4:
        memcpy(words,b,12);
        if(!words[0]||words[0]>115||!words[1]||words[2]>1)return WH_FEATURE_INVALID;
        if(words[2]||!(words[1]==1||words[1]==2||words[1]==4||words[1]==8)){
            uint32_t zero=0;memcpy(b+12,&zero,4);return WH_FEATURE_LOCAL;
        }
        *request=(struct wh_feature_request){words[0],words[1],12,4};
        return WH_FEATURE_HOST;
    case 5:{
        uint32_t format,block,bytes;memcpy(&format,b,4);
        unsigned char planes=0;
        switch(format){
        case 19:case 20:case 44:case 45:planes=2;break;
        case 40:case 55:planes=1;break;
        default:if(wh_fp_format(format,&block,&bytes))planes=1;break;
        }
        if(!planes)return WH_FEATURE_INVALID;
        b[4]=planes;return WH_FEATURE_LOCAL;
    }
    case 12:{
        uint32_t version;memcpy(&version,b,4);
        if(version!=1&&version!=2)return WH_FEATURE_INVALID;
        version=1;memcpy(b,&version,4);return WH_FEATURE_LOCAL;
    }
    case 27:case 32:
        memset(b,0,minimum);return WH_FEATURE_LOCAL;
    default:return WH_FEATURE_UNSUPPORTED;
    }
}
#endif
