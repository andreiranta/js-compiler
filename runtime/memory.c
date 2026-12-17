#include "memory.h"

#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

_Static_assert(sizeof(ObjHeader) == 8, "ObjHeader must be 8 bytes");
_Static_assert(offsetof(ObjString, length) == 8, "ObjString.length must be at offset 8");
_Static_assert(offsetof(ObjString, data) == 16, "ObjString.data must be at offset 16");

static uint64_t live_allocs = 0;

static int is_heap_object(int64_t val) {
    // val == 0 guards the temporary placeholder returned by console.log()
    // (bit 0 == 1) means inline primitive (i32, bool, etc.)
    // printf("is_heap_object: val=%lb\n", val);
    if (val == 0 || (val & 1) != 0) {
        return 0;
    }
    ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
    return hdr->refcount != STATIC_REFCOUNT; // if STATIC_REFCOUNT then we are dealing with .rodata, not the heap
}

void rt_retain(int64_t val) {
    if (!is_heap_object(val)) {
        return;
    }
    ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
    hdr->refcount++;

#ifdef DEBUG_MEM
    printf("[retain]  obj=%p type=%u rc=%u\n", (void *)hdr, hdr->type, hdr->refcount);
#endif
}

void rt_release(int64_t val) {
    if (!is_heap_object(val)) {
        return;
    }
    ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
    hdr->refcount--;

#ifdef DEBUG_MEM
    printf("[release] obj=%p type=%u rc=%u\n", (void *)hdr, hdr->type, hdr->refcount);
#endif

    if (hdr->refcount > 0) {
        return;
    }

    switch (hdr->type) {
        case OBJ_HEAP_NUMBER:
            break;
        case OBJ_STRING:
            break;
        case OBJ_ARRAY:
            // Child element release + backing buffer free will plug in here
            break;
        default:
            fprintf(stderr, "Fatal: unknown heap object type %u\n", hdr->type);
            exit(1);
    }

    live_allocs--;
#ifdef DEBUG_MEM
    printf("[free]    obj=%p type=%u (live=%llu)\n",
           (void *)hdr, hdr->type, (unsigned long long)live_allocs);
#endif
    free(hdr);
}

int8_t rt_is_truthy_obj(int64_t val) {
    if (val == 0) {
        return 0;
    }
    ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
    switch (hdr->type) {
        case OBJ_STRING:
            return ((ObjString *)hdr)->length != 0;
        case OBJ_ARRAY:
            return 1; // Arrays (even []) are always truthy in JS
        default:
            return 1;
    }
}

int64_t rt_string_new(const char *bytes, uint32_t length) {
    ObjString *str = (ObjString *)malloc(sizeof(ObjString) + (size_t)length + 1);
    if (!str) {
        fprintf(stderr, "Fatal: out of memory\n");
        exit(1);
    }

    str->header.refcount = 1;
    str->header.type = OBJ_STRING;
    str->length = length;
    str->reserved = 0;
    if (length > 0) {
        memcpy(str->data, bytes, length);
    }
    str->data[length] = '\0';
    printf("rt_string_new: str=%p len=%u data='%s'\n", (void *)str, length, str->data);

    live_allocs++;
#ifdef DEBUG_MEM
    printf("[alloc]   obj=%p type=%u len=%u (live=%llu)\n",
           (void *)str, str->header.type, length, (unsigned long long)live_allocs);
#endif

    return (int64_t)(uintptr_t)str;
}