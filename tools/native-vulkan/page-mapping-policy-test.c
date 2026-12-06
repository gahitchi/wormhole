/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../guest/page-mapping-policy.h"
#include <assert.h>
#include <stdio.h>
typedef struct { const void *deny; } Reader;
static int read_copy(void *ctx,const void *src,void *dst,size_t bytes){
    if(src==((Reader *)ctx)->deny)return 0;
    memcpy(dst,src,bytes);return 1;
}
int main(void){
    const uint64_t p=WH_MAP_PAGE,source=16*p,destination=128*p;
    WhPageRange ranges[]={{0,1,3},{1,7,5},{2,0,2},{3,UINT32_MAX,UINT32_MAX},{0,0,1}};
    WhPageBatch batches[]={{destination,5,0,ranges},{destination+2*p,2,0,ranges+1},{destination+3*p,0,0,NULL}};
    Reader reader={0};WhPageSnapshot s={0};
    assert(wh_page_snapshot(&s,3,batches,source,8,read_copy,&reader)==WH_MAP_OK);
    assert(s.count==3&&s.range_count==7&&s.changed_pages==18);
    assert(s.batches[0].ranges!=ranges&&s.batches[1].ranges!=ranges+1);
    ranges[0].count=99;assert(s.batches[0].ranges[0].count==3);ranges[0].count=3;
    batches[0].destination=0;assert(s.batches[0].destination==destination);batches[0].destination=destination;
    wh_page_snapshot_free(&s);assert(!s.batches&&!s.count);
    unsigned negatives=0;
#define BAD(expr) do{assert((expr)!=WH_MAP_OK&&!s.batches&&!s.count);negatives++;}while(0)
    BAD(wh_page_snapshot(&s,0,batches,source,8,read_copy,&reader));
    BAD(wh_page_snapshot(&s,3,batches,source+1,8,read_copy,&reader));
    BAD(wh_page_snapshot(&s,WH_MAP_MAX_BATCHES+1,batches,source,8,read_copy,&reader));
    BAD(wh_page_snapshot(&s,3,batches,UINT64_MAX&~(p-1),8,read_copy,&reader));
    BAD(wh_page_snapshot(&s,3,batches,source,7,read_copy,&reader));
    BAD(wh_page_snapshot(&s,3,batches,0,8,read_copy,&reader));
    reader.deny=ranges+1;BAD(wh_page_snapshot(&s,3,batches,source,8,read_copy,&reader));reader.deny=NULL;
    WhPageBatch bad={destination,1,0,NULL};
    BAD(wh_page_snapshot(&s,1,&bad,source,8,read_copy,&reader));
    bad=(WhPageBatch){source,5,0,ranges};
    BAD(wh_page_snapshot(&s,1,&bad,source,8,read_copy,&reader));
    bad.destination=UINT64_MAX&~(p-1);
    BAD(wh_page_snapshot(&s,1,&bad,source,8,read_copy,&reader));
    WhPageRange large={2,0,WH_MAP_MAX_PAGES+1};
    bad=(WhPageBatch){destination,1,0,&large};
    BAD(wh_page_snapshot(&s,1,&bad,source,8,read_copy,&reader));
    large=(WhPageRange){4,0,1};
    BAD(wh_page_snapshot(&s,1,&bad,source,8,read_copy,&reader));
    WhPageRange unmap[]={{2,0,4},{3,0,9}};
    bad=(WhPageBatch){destination,2,0,unmap};
    assert(wh_page_snapshot(&s,1,&bad,0,0,read_copy,&reader)==WH_MAP_OK&&s.changed_pages==4);
    wh_page_snapshot_free(&s);
    printf("V07 PAGE_MAPPING_POLICY PASS modes=4 immutable=1 overlap_order=1 negatives=%u\n",negatives);
    return 0;
}
