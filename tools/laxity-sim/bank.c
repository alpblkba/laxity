#include "bank.h"

#include <string.h>

// the FIFO depth and the eight words of a descriptor fetch are assumptions that nobody has checked against RM0456.
#define FIFO_WORDS       8u
#define DESCRIPTOR_WORDS 8u

typedef enum { CPU, PORT0, PORT1, REQUESTERS, NOBODY = REQUESTERS } requester_id_t;

typedef struct {
    requester_id_t last;       // the one served last, however long ago
    requester_id_t previous;   // the one served in the cycle before this one
    bool turning;              // the CPU is chosen and this bank spent the last cycle idle for it
} bank_t;

typedef struct {
    bool busy;
    bool remembered;           // one trigger that arrived while the channel was busy
    uint64_t next_trigger;
    uint32_t channels_left;    // blocks this trigger still owes, the running one included
    uint32_t to_read;
    uint32_t fifo;
    uint32_t to_write;
    uint32_t to_fetch;
} dma_t;

static requester_id_t arbitrate(bank_t *bank, const bool asks[REQUESTERS], unsigned rules)
{
    requester_id_t next = NOBODY;

    if (bank->turning) {
        bank->turning = false;
        next = CPU;
    } else if ((rules & BANK_KEEP_GRANT) != 0u && bank->previous == CPU && asks[CPU]) {
        next = CPU;
    } else {
        for (unsigned i = 1u; i <= REQUESTERS && next == NOBODY; ++i) {
            requester_id_t candidate = (requester_id_t)((bank->last + i) % REQUESTERS);
            if (asks[candidate]) { next = candidate; }
        }
        // the bank stays with a DMA port it served last, so the CPU pays the idle cycle however long ago that was. paying it only right after the port was served leaves a victim that rarely accesses the descriptor page's bank about one cycle per block too cheap.
        if (next == CPU && (rules & BANK_IDLE_CYCLE) != 0u &&
            (bank->last == PORT0 || bank->last == PORT1)) {
            bank->turning = true;
            next = NOBODY;
        }
    }
    bank->previous = next;
    if (next != NOBODY) { bank->last = next; }
    return next;
}

static void start_block(dma_t *dma, const bank_requester_t *requester)
{
    dma->to_read = requester->xacts_per_block;
    dma->to_write = requester->xacts_per_block;
    dma->fifo = 0u;
    dma->to_fetch = DESCRIPTOR_WORDS;
}

static void start_channels(dma_t *dma, const bank_requester_t *requester)
{
    dma->busy = true;
    dma->channels_left = requester->channels;
    start_block(dma, requester);
}

bool bank_run(const bank_program_t *program, const bank_requester_t *requester,
              const uint8_t region[BANK_OBJECTS], uint32_t phase_cyc, unsigned rules,
              bank_result_t *out)
{
    bank_t banks[BANK_COUNT];
    dma_t dma = { .next_trigger = phase_cyc };
    bank_result_t result = {0};
    const bool has_victim = program->length > 0u && program->iterations > 0u;
    const bool has_traffic = requester->channels > 0u && requester->period_cyc != BANK_ARMED;
    uint32_t at = 0u, iteration = 0u;
    uint64_t ready = 0u;          // the first cycle the next instruction may issue in
    bool waiting = false;         // a beat of the CPU has not been served
    bool load_waiting = false;    // and it is a load's, which holds every later instruction
    unsigned cpu_bank = 0u;

    for (unsigned i = 0u; i < BANK_OBJECTS; ++i) {
        if (region[i] < 1u || region[i] > BANK_COUNT) { return false; }
    }
    if ((has_traffic && requester->xacts_per_block == 0u) || (!has_victim && !has_traffic)) {
        return false;
    }
    for (unsigned i = 0u; i < BANK_COUNT; ++i) {
        banks[i] = (bank_t){ .last = NOBODY, .previous = NOBODY };
    }
    const unsigned data_bank = region[BANK_DATA] - 1u;
    const unsigned descriptor_bank = region[BANK_DESCRIPTORS] - 1u;

    for (uint64_t now = 0u;; ++now) {
        bool asks[BANK_COUNT][REQUESTERS] = {{false}};
        requester_id_t served[BANK_COUNT];

        if (has_traffic && now >= dma.next_trigger) {
            if (!dma.busy) {
                start_channels(&dma, requester);
            } else if (requester->period_cyc != 0u && dma.remembered) {
                result.triggers_lost++;
            } else if (requester->period_cyc != 0u) {
                dma.remembered = true;
            }
            dma.next_trigger += requester->period_cyc;
        }

        if (waiting) { asks[cpu_bank][CPU] = true; }
        if (dma.busy) {
            if (dma.to_read > 0u && dma.fifo < FIFO_WORDS) { asks[data_bank][PORT0] = true; }
            if (dma.fifo > 0u) { asks[data_bank][PORT1] = true; }
            if (dma.to_write == 0u) { asks[descriptor_bank][PORT1] = true; }
        }
        for (unsigned i = 0u; i < BANK_COUNT; ++i) {
            served[i] = arbitrate(&banks[i], asks[i], rules);
        }

        if (waiting) {
            if (served[cpu_bank] == CPU) {
                waiting = false;
                if (load_waiting) {
                    load_waiting = false;
                    ready = now + (program->instr[at].uses_load ? 1u : 0u);
                }
            } else {
                result.cpu_wait_cyc[cpu_bank]++;
            }
        }
        if (dma.busy) {
            if (dma.to_write == 0u) {
                if (served[descriptor_bank] == PORT1 && --dma.to_fetch == 0u) {
                    if (--dma.channels_left > 0u) {
                        start_block(&dma, requester);
                    } else if (dma.remembered) {
                        dma.remembered = false;
                        start_channels(&dma, requester);
                    } else {
                        dma.busy = false;
                    }
                }
            } else if (served[data_bank] == PORT0) {
                dma.to_read--;
                dma.fifo++;
            } else if (served[data_bank] == PORT1) {
                dma.fifo--;
                if (--dma.to_write == 0u) {
                    result.blocks++;
                    if (!has_victim) {
                        result.window_cyc = now + 1u;
                        break;
                    }
                }
            }
        }

        if (!has_victim || load_waiting || now < ready) { continue; }
        // the window closes in the cycle an instruction after the last one could issue.
        if (iteration == program->iterations) {
            result.window_cyc = now;
            break;
        }
        const bank_instr_t *instr = &program->instr[at];
        const bool is_access = instr->kind == BANK_LOAD || instr->kind == BANK_STORE;
        if (is_access && waiting) { continue; }
        ready = now + (instr->kind == BANK_BRANCH ? 2u : 1u);
        if (is_access) {
            waiting = true;
            load_waiting = instr->kind == BANK_LOAD;
            cpu_bank = region[instr->object] - 1u;
        }
        if (++at == program->length) {
            at = 0u;
            iteration++;
        }
    }
    *out = result;
    return true;
}
