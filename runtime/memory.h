#ifndef RUNTIME_MEMORY_H
#define RUNTIME_MEMORY_H

#include <stdint.h>

#define STATIC_REFCOUNT UINT32_MAX

// stuff defined on the heap
typedef enum {
    OBJ_HEAP_NUMBER = 1,
    OBJ_STRING = 2,
    OBJ_ARRAY  = 3,
} ObjType;

typedef struct {
    uint32_t refcount; // STATIC_REFCOUNT for immortal .rodata literals
    uint32_t type;     // ObjType
} ObjHeader;

typedef struct {
    ObjHeader header;
    uint32_t length;   // Byte length (excluding trailing '\0')
    uint32_t reserved; // Keeps data[] 8-byte aligned at offset 16
    char data[];       // UTF-8 bytes + '\0'
} ObjString;

// when a value / data type is subscribed to, we can increase the refcount (preventing it from being freed)
void rt_retain(int64_t val);
// when a value / data type is unsubscribed from, we can decrease the refcount (allowing it to be freed if it reaches 0)
void rt_release(int64_t val);
// dealing with javascript's schenanigans when it comes to truthy and falsy values
int8_t rt_is_truthy_obj(int64_t val);

int64_t rt_string_new(const char *bytes, uint32_t length);

#endif