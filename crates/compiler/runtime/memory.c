#include "memory.h"

#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>

_Static_assert(sizeof(ObjHeader) == 8, "ObjHeader must be 8 bytes");
_Static_assert(offsetof(ObjHeader, type) == 4, "ObjHeader.type must be at offset 4");
_Static_assert(offsetof(ObjHeader, flags) == 6, "ObjHeader.flags must be at offset 6");
_Static_assert(offsetof(ObjString, length) == 8, "ObjString.length must be at offset 8");
_Static_assert(offsetof(ObjString, data) == 16, "ObjString.data must be at offset 16");
_Static_assert(sizeof(ObjHeapNumber) == 16, "ObjHeapNumber must be 16 bytes");
_Static_assert(offsetof(ObjHeapNumber, value) == 8, "ObjHeapNumber.value must be at offset 8");
_Static_assert(sizeof(ObjArray) == 32, "ObjArray must be 32 bytes");
_Static_assert(offsetof(ObjArray, length) == 8, "ObjArray.length must be at offset 8");
_Static_assert(offsetof(ObjArray, elem_kind) == 16, "ObjArray.elem_kind must be at offset 16");
_Static_assert(offsetof(ObjArray, data) == 24, "ObjArray.data must be at offset 24");

static uint64_t live_allocs = 0;

int rt_is_object_ptr(int64_t val) {
    return val != 0 && (val & 1) == 0;
}

double rt_to_double(int64_t val) {
    if ((val & 1) == 1) {
        uint8_t tag = (uint8_t)(val & TAG_MASK);
        if (tag == TAG_I32) {
            return (double)(int32_t)((uint64_t)val >> 32);
        }
        if (tag == TAG_UNDEFINED) {
            fprintf(stderr, "TypeError: expected number, got undefined\n");
            exit(1);
        }
        if (tag == TAG_NULL) {
            fprintf(stderr, "TypeError: expected number, got null\n");
            exit(1);
        }
        fprintf(stderr, "TypeError: expected number\n");
        exit(1);
    }
    if (val == 0) {
        fprintf(stderr, "TypeError: expected number, got undefined\n");
        exit(1);
    }
    ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
    if (hdr->type == OBJ_HEAP_NUMBER) {
        return ((ObjHeapNumber *)hdr)->value;
    }
    fprintf(stderr, "TypeError: expected number\n");
    exit(1);
}

uint64_t rt_track_alloc(void) {
    return ++live_allocs;
}

static int is_heap_object(int64_t val) {
    // val == 0 guards uninitialized slots
    // (bit 0 == 1) covers all inline primitives (i32, bool, undefined, null).
    if (!rt_is_object_ptr(val)) {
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
    fprintf(stderr, "[retain]  obj=%p type=%u rc=%u\n", (void *)hdr, hdr->type, hdr->refcount);
#endif
}

void rt_release(int64_t val) {
    if (!is_heap_object(val)) {
        return;
    }
    ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
    hdr->refcount--;

#ifdef DEBUG_MEM
    fprintf(stderr, "[release] obj=%p type=%u rc=%u\n", (void *)hdr, hdr->type, hdr->refcount);
#endif

    if (hdr->refcount > 0) {
        return;
    }

    switch (hdr->type) {
        case OBJ_HEAP_NUMBER:
            break;
        case OBJ_STRING:
            break;
        case OBJ_ARRAY: {
            ObjArray *arr = (ObjArray *)hdr;
            if (arr->elem_kind == ARR_DYN && arr->data != NULL) {
                int64_t *items = (int64_t *)arr->data;
                for (uint32_t i = 0; i < arr->length; i++) {
                    rt_release(items[i]);
                }
            }
            free(arr->data);
            arr->data = NULL;
            break;
        }
        default:
            fprintf(stderr, "Fatal: unknown heap object type %u\n", hdr->type);
            exit(1);
    }

    live_allocs--;
#ifdef DEBUG_MEM
    fprintf(stderr, "[free]    obj=%p type=%u (live=%llu)\n",
           (void *)hdr, hdr->type, (unsigned long long)live_allocs);
#endif
    free(hdr);
}

int8_t rt_is_truthy_obj(int64_t val) {
    if (val == 0) {
        fprintf(stderr, "Fatal: uninitialized dynamic value\n");
        exit(1);
    }
    ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
    switch (hdr->type) {
        case OBJ_HEAP_NUMBER: {
            double n = ((ObjHeapNumber *)hdr)->value;
            return n != 0.0 && !isnan(n);
        }
        case OBJ_STRING:
            return ((ObjString *)hdr)->length != 0;
        case OBJ_ARRAY:
            return 1; // Arrays (even []) are always truthy in JS
        default:
            return 1;
    }
}

static int is_i32(int64_t val) {
    return (val & 1) == 1 && (uint8_t)(val & TAG_MASK) == TAG_I32;
}

static int is_number(int64_t val) {
    if (is_i32(val)) {
        return 1;
    }
    if (rt_is_object_ptr(val)) {
        ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
        return hdr->type == OBJ_HEAP_NUMBER;
    }
    return 0;
}

int8_t rt_strict_eq(int64_t lhs, int64_t rhs) {
    // Fast path for identical tags or pointers (still reject NaN === NaN)
    if (lhs == rhs) {
        if (rt_is_object_ptr(lhs)) {
            ObjHeader *hdr = (ObjHeader *)(uintptr_t)lhs;
            if (hdr->type == OBJ_HEAP_NUMBER) {
                double v = ((ObjHeapNumber *)hdr)->value;
                return v == v ? 1 : 0;
            }
        }
        return 1;
    }

    // Covers i32 vs ObjHeapNumber, ObjHeapNumber vs ObjHeapNumber, and 0 === -0
    if (is_number(lhs) && is_number(rhs)) {
        return rt_to_double(lhs) == rt_to_double(rhs) ? 1 : 0;
    }

    // Strings compare by UTF-16 code-unit length and code units (handles embedded 0x0000)
    if (rt_is_object_ptr(lhs) && rt_is_object_ptr(rhs)) {
        ObjHeader *lhdr = (ObjHeader *)(uintptr_t)lhs;
        ObjHeader *rhdr = (ObjHeader *)(uintptr_t)rhs;
        if (lhdr->type == OBJ_STRING && rhdr->type == OBJ_STRING) {
            ObjString *ls = (ObjString *)lhdr;
            ObjString *rs = (ObjString *)rhdr;
            if (ls->length != rs->length) {
                return 0;
            }
            if (ls->length == 0) {
                return 1;
            }
            return memcmp(ls->data, rs->data,
                          (size_t)ls->length * sizeof(uint16_t)) == 0 ? 1 : 0;
        }
    }

    return 0;
}
