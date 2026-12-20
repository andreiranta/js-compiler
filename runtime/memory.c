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

static int is_object_ptr(int64_t val) {
    return val != 0 && (val & 1) == 0;
}

static int is_heap_object(int64_t val) {
    // val == 0 guards the temporary placeholder returned by console.log()
    // (bit 0 == 1) means inline primitive (i32, bool, etc.)
    if (!is_object_ptr(val)) {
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
    str->header.flags = 0;
    str->length = length;
    str->reserved = 0;
    if (length > 0) {
        memcpy(str->data, bytes, length);
    }
    str->data[length] = '\0';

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
    num->header.flags = 0;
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
        if ((uint8_t)(val & TAG_MASK) == TAG_I32) {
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
    return rt_box_number(to_double(lhs) + to_double(rhs));
}

int64_t rt_sub_num(int64_t lhs, int64_t rhs) {
    return rt_box_number(to_double(lhs) - to_double(rhs));
}

int64_t rt_mul_num(int64_t lhs, int64_t rhs) {
    return rt_box_number(to_double(lhs) * to_double(rhs));
}

int64_t rt_div_num(int64_t lhs, int64_t rhs) {
    return rt_box_number(to_double(lhs) / to_double(rhs));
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

static int is_i32(int64_t val) {
    return (val & 1) == 1 && (uint8_t)(val & TAG_MASK) == TAG_I32;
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

static ObjArray *expect_array(int64_t val) {
    if (!is_object_ptr(val)) {
        fprintf(stderr, "TypeError: expected array\n");
        exit(1);
    }
    ObjHeader *hdr = (ObjHeader *)(uintptr_t)val;
    if (hdr->type != OBJ_ARRAY) {
        fprintf(stderr, "TypeError: expected array\n");
        exit(1);
    }
    return (ObjArray *)hdr;
}

static uint32_t check_array_length(double len) {
    if (isnan(len) || isinf(len) || len < 0.0 || floor(len) != len || len > (double)UINT32_MAX) {
        fprintf(stderr, "RangeError: Invalid array length (%.15g)\n", len);
        exit(1);
    }
    return (uint32_t)len;
}

void rt_bounds_error(double idx, uint32_t length) {
    fprintf(stderr, "RangeError: Array index out of bounds (index=%.15g, length=%u)\n",
            idx, length);
    exit(1);
}

static uint32_t check_array_index(double idx, uint32_t length) {
    if (isnan(idx) || isinf(idx) || idx < 0.0 || floor(idx) != idx || idx >= (double)length) {
        rt_bounds_error(idx, length);
    }
    return (uint32_t)idx;
}

uint32_t rt_check_index_dyn(int64_t idx_val, uint32_t length) {
    return check_array_index(to_double(idx_val), length);
}

static void ensure_array_capacity(ObjArray *arr, size_t elem_size) {
    if (arr->length < arr->capacity) {
        return;
    }
    if (arr->capacity == UINT32_MAX) {
        fprintf(stderr, "RangeError: Maximum array length exceeded\n");
        exit(1);
    }
    uint32_t new_cap;
    if (arr->capacity == 0) {
        new_cap = 4;
    } else if (arr->capacity > UINT32_MAX / 2) {
        new_cap = UINT32_MAX;
    } else {
        new_cap = arr->capacity * 2;
    }
    if ((size_t)new_cap > SIZE_MAX / elem_size) {
        fprintf(stderr, "Fatal: out of memory\n");
        exit(1);
    }
    void *new_data = realloc(arr->data, (size_t)new_cap * elem_size);
    if (!new_data) {
        fprintf(stderr, "Fatal: out of memory\n");
        exit(1);
    }
    arr->data = new_data;
    arr->capacity = new_cap;
}

static ObjArray *alloc_array(uint32_t length, ArrayElemKind kind, void *data) {
    ObjArray *arr = (ObjArray *)malloc(sizeof(ObjArray));
    if (!arr) {
        free(data);
        fprintf(stderr, "Fatal: out of memory\n");
        exit(1);
    }
    arr->header.refcount = 1;
    arr->header.type = OBJ_ARRAY;
    arr->header.flags = 0;
    arr->length = length;
    arr->capacity = length;
    arr->elem_kind = (uint8_t)kind;
    arr->data = data;

    live_allocs++;
#ifdef DEBUG_MEM
    printf("[alloc]   obj=%p type=%u kind=%u len=%u (live=%llu)\n",
           (void *)arr, (unsigned)arr->header.type, (unsigned)arr->elem_kind,
           length, (unsigned long long)live_allocs);
#endif
    return arr;
}

int64_t rt_array_new_f64(uint32_t length) {
    void *data = NULL;
    if (length > 0) {
        if ((size_t)length > SIZE_MAX / sizeof(double)) {
            fprintf(stderr, "Fatal: out of memory\n");
            exit(1);
        }
        data = malloc((size_t)length * sizeof(double));
        if (!data) {
            fprintf(stderr, "Fatal: out of memory\n");
            exit(1);
        }
    }
    return (int64_t)(uintptr_t)alloc_array(length, ARR_F64, data);
}

int64_t rt_array_new_dyn(uint32_t length) {
    void *data = NULL;
    if (length > 0) {
        data = calloc((size_t)length, sizeof(int64_t));
        if (!data) {
            fprintf(stderr, "Fatal: out of memory\n");
            exit(1);
        }
    }
    return (int64_t)(uintptr_t)alloc_array(length, ARR_DYN, data);
}

int64_t rt_array_new_undef(double length) {
    return rt_array_new_dyn(check_array_length(length));
}

int64_t rt_array_new_undef_dyn(int64_t len_val) {
    return rt_array_new_undef(to_double(len_val));
}

double rt_array_push_f64(int64_t arr_val, double item) {
    ObjArray *arr = (ObjArray *)(uintptr_t)arr_val;
    ensure_array_capacity(arr, sizeof(double));
    ((double *)arr->data)[arr->length++] = item;
    return (double)arr->length;
}

double rt_array_push_dyn(int64_t arr_val, int64_t item) {
    ObjArray *arr = (ObjArray *)(uintptr_t)arr_val;
    ensure_array_capacity(arr, sizeof(int64_t));
    // Takes ownership of `item` directly (no extra retain).
    ((int64_t *)arr->data)[arr->length++] = item;
    return (double)arr->length;
}

double rt_array_push_dyn_checked(int64_t arr_val, int64_t item) {
    ObjArray *arr = expect_array(arr_val);
    if (arr->elem_kind == ARR_F64) {
        double v = to_double(item);
        double new_len = rt_array_push_f64(arr_val, v);
        rt_release(item);
        return new_len;
    }
    return rt_array_push_dyn(arr_val, item);
}

double rt_get_length(int64_t obj_val) {
    ObjArray *arr = expect_array(obj_val);
    return (double)arr->length;
}

int64_t rt_array_get_dyn(int64_t arr_val, int64_t idx_val) {
    ObjArray *arr = expect_array(arr_val);
    uint32_t idx = check_array_index(to_double(idx_val), arr->length);
    if (arr->elem_kind == ARR_F64) {
        return rt_box_number(((double *)arr->data)[idx]);
    }
    int64_t item = ((int64_t *)arr->data)[idx];
    rt_retain(item);
    return item;
}

void rt_array_set_dyn(int64_t arr_val, int64_t idx_val, int64_t item_val) {
    ObjArray *arr = expect_array(arr_val);
    uint32_t idx = check_array_index(to_double(idx_val), arr->length);
    if (arr->elem_kind == ARR_F64) {
        ((double *)arr->data)[idx] = to_double(item_val);
        return;
    }
    int64_t *items = (int64_t *)arr->data;
    int64_t old = items[idx];
    rt_retain(item_val);
    items[idx] = item_val;
    rt_release(old);
}