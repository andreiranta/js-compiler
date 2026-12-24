#include "memory.h"

#include <stdio.h>
#include <stdlib.h>
#include <math.h>

int64_t rt_number_new(double value) {
    ObjHeapNumber *num = (ObjHeapNumber *)malloc(sizeof(ObjHeapNumber));
    if (!num) {
        fprintf(stderr, "Fatal: out of memory\n");
        exit(1);
    }
    num->header.refcount = 1;
    num->header.type = OBJ_HEAP_NUMBER;
    num->header.flags = 0;
    num->value = value;

    uint64_t live = rt_track_alloc();
    (void)live;
#ifdef DEBUG_MEM
    fprintf(stderr, "[alloc]   obj=%p type=%u val=%.17g (live=%llu)\n",
           (void *)num, num->header.type, value, (unsigned long long)live);
#endif
    return (int64_t)(uintptr_t)num;
}

int64_t rt_box_number(double res) {
    // Keep exact i32 results unboxed (preserving -0.0 as a heap double)
    if (!isnan(res) && !isinf(res) && res >= (double)INT32_MIN && res <= (double)INT32_MAX) {
        int32_t i = (int32_t)res;
        if ((double)i == res && !(i == 0 && signbit(res))) {
            return (int64_t)(((uint64_t)(uint32_t)i << 32) | TAG_I32);
        }
    }
    return rt_number_new(res);
}

int64_t rt_add_num(int64_t lhs, int64_t rhs) {
    return rt_box_number(rt_to_double(lhs) + rt_to_double(rhs));
}

int64_t rt_sub_num(int64_t lhs, int64_t rhs) {
    return rt_box_number(rt_to_double(lhs) - rt_to_double(rhs));
}

int64_t rt_mul_num(int64_t lhs, int64_t rhs) {
    return rt_box_number(rt_to_double(lhs) * rt_to_double(rhs));
}

int64_t rt_div_num(int64_t lhs, int64_t rhs) {
    return rt_box_number(rt_to_double(lhs) / rt_to_double(rhs));
}

int8_t rt_cmp_num(int64_t lhs, int64_t rhs, int32_t op) {
    double a = rt_to_double(lhs);
    double b = rt_to_double(rhs);
    switch (op) {
        case 0: return a < b;
        case 1: return a <= b;
        case 2: return a > b;
        case 3: return a >= b;
        default: return 0;
    }
}
