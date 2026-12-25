#include "memory.h"

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static ObjString *alloc_string(uint32_t length) {
    ObjString *str = (ObjString *)malloc(
        sizeof(ObjString) + ((size_t)length + 1) * sizeof(uint16_t)
    );
    if (!str) {
        fprintf(stderr, "Fatal: out of memory\n");
        exit(1);
    }

    str->header.refcount = 1;
    str->header.type = OBJ_STRING;
    str->header.flags = 0;
    str->length = length;
    str->reserved = 0;
    str->data[length] = 0;

    uint64_t live = rt_track_alloc();
    (void)live;
#ifdef DEBUG_MEM
    fprintf(stderr, "[alloc]   obj=%p type=%u len=%u (live=%llu)\n",
        (void *)str, str->header.type, length, (unsigned long long)live);
#endif

    return str;
}

static uint32_t clamp_index(double x, uint32_t len) {
    if (isnan(x) || x <= 0.0) {
        return 0;
    }
    if (x >= (double)len) {
        return len;
    }
    return (uint32_t)x;
}

static uint16_t to_uint16(double code) {
    if (isnan(code) || isinf(code) || code == 0.0) {
        return 0;
    }
    if (code > -9007199254740992.0 && code < 9007199254740992.0) {
        return (uint16_t)(int64_t)code;
    }
    return 0;
}

int64_t rt_string_new(const uint16_t *units, uint32_t length) {
    ObjString *str = alloc_string(length);
    if (length > 0) {
        memcpy(str->data, units, (size_t)length * sizeof(uint16_t));
    }
    return (int64_t)(uintptr_t)str;
}

int64_t rt_string_concat(int64_t a_val, int64_t b_val) {
    ObjString *a = (ObjString *)(uintptr_t)a_val;
    ObjString *b = (ObjString *)(uintptr_t)b_val;
    if (a->length > UINT32_MAX - b->length) {
        fprintf(stderr, "Fatal: string length overflow\n");
        exit(1);
    }

    uint32_t total = a->length + b->length;
    ObjString *out = alloc_string(total);
    if (a->length > 0) {
        memcpy(out->data, a->data, (size_t)a->length * sizeof(uint16_t));
    }
    if (b->length > 0) {
        memcpy(out->data + a->length, b->data, (size_t)b->length * sizeof(uint16_t));
    }
    return (int64_t)(uintptr_t)out;
}

int64_t rt_string_slice(int64_t str_val, double start, double end) {
    ObjString *str = (ObjString *)(uintptr_t)str_val;
    uint32_t s = clamp_index(start, str->length);
    uint32_t e = clamp_index(end, str->length);
    if (e <= s) {
        return rt_string_new(NULL, 0);
    }
    return rt_string_new(str->data + s, e - s);
}

double rt_string_char_code_at(int64_t str_val, double idx) {
    ObjString *str = (ObjString *)(uintptr_t)str_val;
    if (isnan(idx) || idx < 0.0 || idx >= (double)str->length) {
        return NAN;
    }
    return (double)str->data[(uint32_t)idx];
}

int64_t rt_string_from_char_code(double code) {
    uint16_t unit = to_uint16(code);
    return rt_string_new(&unit, 1);
}
