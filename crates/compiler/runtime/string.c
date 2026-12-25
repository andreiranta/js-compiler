#include "memory.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int64_t rt_string_new(const uint16_t *units, uint32_t length) {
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
    if (length > 0) {
        memcpy(str->data, units, (size_t)length * sizeof(uint16_t));
    }
    str->data[length] = 0;

    uint64_t live = rt_track_alloc();
    (void)live;
#ifdef DEBUG_MEM
    fprintf(stderr, "[alloc]   obj=%p type=%u len=%u (live=%llu)\n",
           (void *)str, str->header.type, length, (unsigned long long)live);
#endif

    return (int64_t)(uintptr_t)str;
}
