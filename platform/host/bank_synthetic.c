#include "bank.h"

// other instructions after every run of stack accesses.
#define AFTER_RUN 4u
// of 36 stack accesses the read loop makes in one iteration, 9 are stores. a synthetic stream keeps that share.
#define STACK_ACCESSES 36u
#define STACK_STORES   9u

static uint32_t next_random(uint32_t *state)
{
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    return *state;
}

bool bank_synthetic(bank_instr_t *out, uint32_t length, const bank_synthetic_t *shape)
{
    uint32_t random = shape->seed, at = 0u;

    if (length == 0u || shape->seed == 0u || shape->runs == 0u || shape->accesses == 0u ||
        shape->arena_per_65536 > 65536u || shape->stack_per_65536 > 65536u - shape->arena_per_65536) {
        return false;
    }
    while (at < length) {
        const uint32_t draw = next_random(&random) >> 16;
        if (draw < shape->arena_per_65536) {
            out[at++] = (bank_instr_t){ .kind = BANK_LOAD, .object = BANK_BUFFER };
        } else if (draw < shape->arena_per_65536 + shape->stack_per_65536) {
            for (uint32_t run = 0u; run < shape->runs; ++run) {
                for (uint32_t i = 0u; i < shape->accesses && at < length; ++i) {
                    const bool is_store = next_random(&random) % STACK_ACCESSES < STACK_STORES;
                    out[at++] = (bank_instr_t){ .kind = is_store ? BANK_STORE : BANK_LOAD, .object = BANK_STACK };
                }
                for (uint32_t i = 0u; i < AFTER_RUN && at < length; ++i) { out[at++] = (bank_instr_t){ .kind = BANK_ALU }; }
            }
        } else {
            out[at++] = (bank_instr_t){ .kind = BANK_ALU };
        }
    }
    for (uint32_t i = 0u; i < length; ++i) {
        out[i].uses_load = out[i].kind == BANK_ALU && out[i == 0u ? length - 1u : i - 1u].kind == BANK_LOAD;
    }
    return true;
}
