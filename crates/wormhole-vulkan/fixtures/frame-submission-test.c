/* SPDX-License-Identifier: GPL-3.0-only */
/* Compile the production header itself. No software device admission override. */
#include "../../../guest/frame-clock.h"
#include <stdio.h>
#define CHECK(x) do { if(!(x)){fprintf(stderr,"frame submission failed line %d\n",__LINE__);return 1;} } while(0)
int main(void){
    WhFrameClock c={0};
    uint64_t issued=0,pending=0,probe;
    CHECK(frame_submission_token(&c,0));
    CHECK(!frame_submission_token(&c,1));
    CHECK(frame_interval(&c,NULL,16667,2,0)==S_OK);
    CHECK(frame_schedule(&c,0,0,NULL,0)==S_OK);
    CHECK(frame_schedule(&c,2,0,NULL,0)==S_OK);
    CHECK(frame_wait(&c,0,1000,NULL,0,&issued)==S_OK&&issued);
    CHECK(frame_submission_token(&c,issued));
    CHECK(frame_submission_token(&c,issued));
    CHECK(!frame_submission_token(&c,issued+1));
    probe=issued;
    CHECK(frame_wait(&c,2,0,NULL,0,&probe)==S_FALSE&&probe==issued);
    /* Force a future origin in this isolated single-threaded control,
     * so the pending case is independent of CI scheduler timing. */
    c.origin=frame_time_us()+10000000;
    CHECK(frame_wait(&c,0,0,NULL,2,&pending)==S_FALSE&&pending>issued);
    CHECK(frame_submission_token(&c,pending));
    CHECK(frame_submission_token(&c,issued));
    frame_presented(&c,issued);
    CHECK(!frame_submission_token(&c,issued));
    CHECK(frame_submission_token(&c,pending));
    frame_presented(&c,pending);
    CHECK(!frame_submission_token(&c,pending));
    CHECK(frame_interval(&c,NULL,33333,2,0)==S_OK);
    CHECK(!frame_submission_token(&c,issued));
    CHECK(!frame_submission_token(&c,pending));
    CHECK(frame_submission_token(&c,0));
    puts("V07 FRAME SUBMISSION TOKEN PASS issued=1 pending=1 retired=2 repeat=1 epoch=1");
    return 0;
}
