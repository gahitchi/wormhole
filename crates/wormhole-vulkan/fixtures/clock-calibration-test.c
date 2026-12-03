/* SPDX-License-Identifier: GPL-3.0-only */
#include "../../../guest/clock-calibration.h"
#include <assert.h>
#include <stdio.h>
int main(void){
    uint64_t cpu=0,bound=0;
    assert(wh_calibration_bracket(100,110,10000000,20,&cpu,&bound)&&cpu==105&&bound==620);
    assert(wh_calibration_bracket(100,109,10000000,20,&cpu,&bound)&&cpu==104&&bound==620);
    assert(wh_calibration_bracket(UINT64_MAX-8,UINT64_MAX,10000000,0,&cpu,&bound)&&cpu==UINT64_MAX-4&&bound==500);
    assert(!wh_calibration_bracket(10,9,10000000,0,&cpu,&bound));
    assert(!wh_calibration_bracket(0,10,0,0,&cpu,&bound));
    assert(!wh_calibration_bracket(0,UINT64_MAX,1,0,&cpu,&bound));
    assert(!wh_calibration_bracket(0,100001,10000000,0,&cpu,&bound));
    assert(!wh_calibration_bracket(0,0,1,5000001,&cpu,&bound));
    assert(cpu==UINT64_MAX-4&&bound==500);
    assert(wh_calibration_bracket(9,9,10000000,0,&cpu,&bound)&&cpu==9&&bound==100);
    assert(!wh_calibration_bracket(9,9,100,0,&cpu,&bound));
    assert(!wh_calibration_bracket(0,UINT64_MAX,UINT64_MAX,5000000,&cpu,&bound));
    assert(cpu==9&&bound==100);
    puts("V07 CLOCK_CALIBRATION_BRACKET PASS");
    return 0;
}
