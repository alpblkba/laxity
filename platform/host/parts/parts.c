#include "part.h"

#include <string.h>

extern const vb_part_t vb_stm32u585, vb_stm32u5a5, vb_stm32h563;

const vb_part_t *const vb_parts[] = { &vb_stm32u585, &vb_stm32u5a5, &vb_stm32h563 };

const uint32_t vb_part_count = (uint32_t)(sizeof vb_parts / sizeof vb_parts[0]);

const vb_part_t *vb_part_named(const char *id)
{
    for (uint32_t i = 0u; i < vb_part_count; ++i) {
        if (strcmp(vb_parts[i]->id, id) == 0) { return vb_parts[i]; }
    }
    return NULL;
}
