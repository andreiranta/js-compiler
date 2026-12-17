#include "memory.h"

#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>

_Static_assert(sizeof(ObjHeader) == 8, "ObjHeader must be 8 bytes");
_Static_assert(offsetof(ObjString, length) == 8, "ObjString.length must be at offset 8");
_Static_assert(offsetof(ObjString, data) == 16, "ObjString.data must be at offset 16");
_Static_assert(sizeof(ObjHeapNumber) == 16, "ObjHeapNumber must be 16 bytes");
_Static_assert(offsetof(ObjHeapNumber, value) == 8, "ObjHeapNumber.value must be at offset 8");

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

int64_t rt_number_new(double value) {
    ObjHeapNumber *num = (ObjHeapNumber *)malloc(sizeof(ObjHeapNumber));
    if (!num) {
        fprintf(stderr, "Fatal: out of memory\n");
        exit(1);
    }
    num->header.refcount = 1;
    num->header.type = OBJ_HEAP_NUMBER;
    num->value = value;

    live_allocs++;
#ifdef DEBUG_MEM
    printf("[alloc]   obj=%p type=%u val=%.17g (live=%llu)\n",
           (void *)num, num->header.type, value, (unsigned long long)live_allocs);
#endif
    return (int64_t)(uintptr_t)num;
}

static double to_double(int64_t val) {
    if ((val & 1) == 1) {
        if ((uint8_t)(val & 0xFF) == 0x01) { // TAG_I32
            return (double)(int32_t)((uint64_t)val >> 32);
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

static int64_t box_result(double res) {
    // Keep exact i32 results unboxed (preserving -0.0 as a heap double)
    if (!isnan(res) && !isinf(res) && res >= (double)INT32_MIN && res <= (double)INT32_MAX) {
        int32_t i = (int32_t)res;
        if ((double)i == res && !(i == 0 && signbit(res))) {
            return (int64_t)(((uint64_t)(uint32_t)i << 32) | 0x01);
        }
    }
    return rt_number_new(res);
}

int64_t rt_add_num(int64_t lhs, int64_t rhs) {
    return box_result(to_double(lhs) + to_double(rhs));
}

int64_t rt_sub_num(int64_t lhs, int64_t rhs) {
    return box_result(to_double(lhs) - to_double(rhs));
}

int64_t rt_mul_num(int64_t lhs, int64_t rhs) {
    return box_result(to_double(lhs) * to_double(rhs));
}

int64_t rt_div_num(int64_t lhs, int64_t rhs) {
    return box_result(to_double(lhs) / to_double(rhs));
}

int8_t rt_cmp_num(int64_t lhs, int64_t rhs, int32_t op) {
    double a = to_double(lhs);
    double b = to_double(rhs);
    switch (op) {
        case 0: return a < b;
        case 1: return a <= b;
        case 2: return a > b;
        case 3: return a >= b;
        default: return 0;
    }
}

static int is_object_ptr(int64_t val) {
    return val != 0 && (val & 1) == 0;
}

static int is_i32(int64_t val) {
    return (val & 1) == 1 && (uint8_t)(val & 0xFF) == 0x01;
}

static int is_number(int64_t val) {
    if (is_i32(val)) {
        return 1;
    }
    if (is_object_ptr(val)) {
        ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
        return hdr->type == OBJ_HEAP_NUMBER;
    }
    return 0;
}

int8_t rt_strict_eq(int64_t lhs, int64_t rhs) {
    // Fast path for identical tags or pointers (still reject NaN === NaN)
    if (lhs == rhs) {
        if (is_object_ptr(lhs)) {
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
        return to_double(lhs) == to_double(rhs) ? 1 : 0;
    }

    // Strings compare by byte length and UTF-8 bytes (handles embedded '\0')
    if (is_object_ptr(lhs) && is_object_ptr(rhs)) {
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
            return memcmp(ls->data, rs->data, ls->length) == 0 ? 1 : 0;
        }
    }

    return 0;
}