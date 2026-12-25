#include "memory.h"

#include <stdio.h>
#include <stdlib.h>
#include <math.h>
#include <string.h>

static ObjArray *expect_array(int64_t val) {
    if (!rt_is_object_ptr(val)) {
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
    return check_array_index(rt_to_double(idx_val), length);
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

    uint64_t live = rt_track_alloc();
    (void)live;
#ifdef DEBUG_MEM
    fprintf(stderr, "[alloc]   obj=%p type=%u kind=%u len=%u (live=%llu)\n",
           (void *)arr, (unsigned)arr->header.type, (unsigned)arr->elem_kind,
           length, (unsigned long long)live);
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
    uint32_t len = check_array_length(length);
    int64_t arr_val = rt_array_new_dyn(len);
    ObjArray *arr = (ObjArray *)(uintptr_t)arr_val;
    int64_t *items = (int64_t *)arr->data;
    for (uint32_t i = 0; i < len; i++) {
        items[i] = TAG_UNDEFINED;
    }
    return arr_val;
}

int64_t rt_array_new_undef_dyn(int64_t len_val) {
    return rt_array_new_undef(rt_to_double(len_val));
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
    // Borrows `item` and retains it for the array.
    rt_retain(item);
    ((int64_t *)arr->data)[arr->length++] = item;
    return (double)arr->length;
}

double rt_array_push_dyn_checked(int64_t arr_val, int64_t item) {
    ObjArray *arr = expect_array(arr_val);
    if (arr->elem_kind == ARR_F64) {
        double v = rt_to_double(item);
        double new_len = rt_array_push_f64(arr_val, v);
        return new_len;
    }
    return rt_array_push_dyn(arr_val, item);
}

int64_t rt_array_pop_dyn(int64_t arr_val) {
    ObjArray *arr = expect_array(arr_val);
    if (arr->length == 0) {
        return TAG_UNDEFINED;
    }
    arr->length--;
    if (arr->elem_kind == ARR_F64) {
        return rt_box_number(((double *)arr->data)[arr->length]);
    }
    int64_t *items = (int64_t *)arr->data;
    int64_t item = items[arr->length];
    items[arr->length] = 0; // Ownership transfers directly to caller.
    return item;
}

int64_t rt_array_shift_dyn(int64_t arr_val) {
    ObjArray *arr = expect_array(arr_val);
    if (arr->length == 0) {
        return TAG_UNDEFINED;
    }
    if (arr->elem_kind == ARR_F64) {
        double *items = (double *)arr->data;
        double first = items[0];
        arr->length--;
        if (arr->length > 0) {
            memmove(items, items + 1, (size_t)arr->length * sizeof(double));
        }
        return rt_box_number(first);
    }
    int64_t *items = (int64_t *)arr->data;
    int64_t first = items[0];
    arr->length--;
    if (arr->length > 0) {
        memmove(items, items + 1, (size_t)arr->length * sizeof(int64_t));
    }
    items[arr->length] = 0; // Ownership transfers directly to caller.
    return first;
}

double rt_get_length(int64_t obj_val) {
    if (rt_is_object_ptr(obj_val)) {
        ObjHeader *hdr = (ObjHeader *)(uintptr_t)obj_val;
        if (hdr->type == OBJ_STRING) {
            return (double)((ObjString *)hdr)->length;
        }
    }
    ObjArray *arr = expect_array(obj_val);
    return (double)arr->length;
}

int64_t rt_array_get_dyn(int64_t arr_val, int64_t idx_val) {
    ObjArray *arr = expect_array(arr_val);
    uint32_t idx = check_array_index(rt_to_double(idx_val), arr->length);
    if (arr->elem_kind == ARR_F64) {
        return rt_box_number(((double *)arr->data)[idx]);
    }
    int64_t item = ((int64_t *)arr->data)[idx];
    rt_retain(item);
    return item;
}

void rt_array_set_dyn(int64_t arr_val, int64_t idx_val, int64_t item_val) {
    ObjArray *arr = expect_array(arr_val);
    uint32_t idx = check_array_index(rt_to_double(idx_val), arr->length);
    if (arr->elem_kind == ARR_F64) {
        ((double *)arr->data)[idx] = rt_to_double(item_val);
        return;
    }
    int64_t *items = (int64_t *)arr->data;
    int64_t old = items[idx];
    rt_retain(item_val);
    items[idx] = item_val;
    rt_release(old);
}
