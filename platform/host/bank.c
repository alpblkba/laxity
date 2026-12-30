#include "bank.h"

#include <string.h>

// a word that was read can be written this many cycles later. it was chosen on one recorded point, the read loop with its stack in SRAM3 beside a second channel with a FIFO of two words and no trigger. with 1 to 3 cycles the model adds about 41,960 cycles there and with 4 or 5 about 28,675, where the board added 28,944.
#ifndef BANK_WRITE_LATENCY
#define BANK_WRITE_LATENCY 4u
#endif

enum { CPU, PORT0, PORT1, NOBODY };

// next_served[last][asks] is the requester a round robin after last serves, with one bit of asks per requester.
static const uint8_t next_served[4][8] = {
    [CPU]    = { NOBODY, CPU, PORT0, PORT0, PORT1, PORT1, PORT0, PORT0 },
    [PORT0]  = { NOBODY, CPU, PORT0, CPU,   PORT1, PORT1, PORT1, PORT1 },
    [PORT1]  = { NOBODY, CPU, PORT0, CPU,   PORT1, CPU,   PORT0, CPU },
    [NOBODY] = { NOBODY, CPU, PORT0, PORT0, PORT1, PORT1, PORT0, PORT0 },
};

static unsigned arbitrate(bank_state_t *bank, unsigned asks, unsigned rules, uint64_t now)
{
    unsigned next;

    if (bank->is_turning) {
        bank->is_turning = false;
        next = CPU;
    } else if ((asks & (1u << CPU)) != 0u && (rules & BANK_KEEP_GRANT) != 0u && bank->cpu_served_at + 1u == now) {
        next = CPU;
    } else {
        next = next_served[bank->last][asks];
        // the bank stays with a DMA port it served last, so the CPU pays the idle cycle however long ago that was. paying it only right after the port was served leaves a victim that rarely accesses the descriptor page's bank about one cycle per block too cheap.
        if (next == CPU && (rules & BANK_IDLE_CYCLE) != 0u && (bank->last == PORT0 || bank->last == PORT1)) {
            bank->is_turning = true;
            return NOBODY;
        }
    }
    bank->last = (uint8_t)next;
    if (next == CPU) { bank->cpu_served_at = now; }
    return next;
}

static void start_block(bank_machine_t *m, unsigned id)
{
    bank_channel_state_t *c = &m->channel[id];

    c->is_busy = true;
    c->to_read = c->config.xacts_per_block;
    c->to_write = c->config.xacts_per_block;
    c->to_fetch = c->config.descriptor_words;
    m->channels_busy |= 1u << id;
}

static void find_next_trigger(bank_machine_t *m)
{
    m->next_trigger = BANK_NEVER;
    for (unsigned id = 0u; id < BANK_CHANNELS; ++id) {
        if ((m->channels_waiting & (1u << id)) != 0u && m->channel[id].next_trigger < m->next_trigger) {
            m->next_trigger = m->channel[id].next_trigger;
        }
    }
}

static void take_triggers(bank_machine_t *m)
{
    for (unsigned id = 0u; id < BANK_CHANNELS; ++id) {
        bank_channel_state_t *c = &m->channel[id];
        if ((m->channels_waiting & (1u << id)) == 0u || c->next_trigger != m->now) { continue; }
        if (!c->is_busy) {
            start_block(m, id);
        } else if (c->has_remembered) {
            c->triggers_lost++;
        } else {
            c->has_remembered = true;
        }
        if (c->config.period_cyc == 0u) {
            m->channels_waiting &= ~(1u << id);
        } else {
            c->next_trigger += c->config.period_cyc;
        }
    }
    find_next_trigger(m);
}

static bool port_has_beat(const bank_channel_state_t *c, unsigned port, uint64_t now)
{
    if (port == 0u) { return c->to_read > 0u && c->fifo_used < c->config.fifo_xacts; }
    return c->to_write == 0u || (c->fifo_used > 0u && c->writable_at[c->fifo_head] <= now);
}

// a port offers one beat until it is served, and only then looks for the next channel that has one.
static bool port_offers(bank_machine_t *m, unsigned port)
{
    if (m->port_channel[port] < BANK_CHANNELS) { return true; }
    // the busy channels with the one after the last served in bit 0.
    const unsigned first = m->port_last[port] + 1u;
    uint32_t left = (m->channels_busy >> first | m->channels_busy << (BANK_CHANNELS - first)) & ((1u << BANK_CHANNELS) - 1u);
    for (; left != 0u; left &= left - 1u) {
        const unsigned id = (first + (unsigned)__builtin_ctz(left)) % BANK_CHANNELS;
        if (port_has_beat(&m->channel[id], port, m->now)) {
            m->port_channel[port] = (uint8_t)id;
            return true;
        }
    }
    return false;
}

static void port_served(bank_machine_t *m, unsigned port)
{
    const unsigned id = m->port_channel[port];
    bank_channel_state_t *c = &m->channel[id];

    m->port_last[port] = (uint8_t)id;
    m->port_channel[port] = BANK_CHANNELS;
    if (port == 0u) {
        c->writable_at[(c->fifo_head + c->fifo_used) % BANK_FIFO_XACTS] = m->now + BANK_WRITE_LATENCY;
        c->fifo_used++;
        c->to_read--;
    } else if (c->to_write > 0u) {
        c->fifo_head = (uint8_t)((c->fifo_head + 1u) % BANK_FIFO_XACTS);
        c->fifo_used--;
        c->xacts++;
        if (--c->to_write == 0u) {
            c->blocks++;
            m->channels_completed |= 1u << id;
            m->completed_channel = (uint8_t)id;
        }
    } else if (--c->to_fetch == 0u) {
        if (c->config.period_cyc == 0u || c->has_remembered) {
            c->has_remembered = false;
            start_block(m, id);
        } else {
            c->is_busy = false;
            m->channels_busy &= ~(1u << id);
        }
    }
}

// the banks serve the cycle now names. returns whether the CPU's beat was served.
static inline bool step(bank_machine_t *m)
{
    unsigned asks[BANK_COUNT] = {0};
    unsigned port_bank[2] = {0}, offers = 0u;
    bool cpu_served = false;

    m->completed_channel = BANK_CHANNELS;
    if (m->now == m->next_trigger) { take_triggers(m); }
    if (m->channels_busy != 0u) {
        for (unsigned port = 0u; port < 2u; ++port) {
            if (!port_offers(m, port)) { continue; }
            const bank_channel_state_t *c = &m->channel[m->port_channel[port]];
            port_bank[port] = (port == 0u ? c->config.source
                               : c->to_write > 0u ? c->config.destination : c->config.descriptors) - 1u;
            asks[port_bank[port]] |= 1u << (PORT0 + port);
            offers |= 1u << port;
        }
    }
    if (m->cpu_waits) { asks[m->cpu_bank] |= 1u << CPU; }
    // the ports are served after every bank has chosen, since a served read may not feed a write in the same cycle.
    unsigned served = 0u;
    if ((offers & 1u) != 0u) {
        const unsigned next = arbitrate(&m->bank[port_bank[0]], asks[port_bank[0]], m->rules, m->now);
        served |= 1u << next;
        asks[port_bank[0]] = 0u;
    }
    if ((offers & 2u) != 0u && asks[port_bank[1]] != 0u) {
        const unsigned next = arbitrate(&m->bank[port_bank[1]], asks[port_bank[1]], m->rules, m->now);
        served |= 1u << next;
        asks[port_bank[1]] = 0u;
    }
    if (m->cpu_waits && asks[m->cpu_bank] != 0u) {
        served |= 1u << arbitrate(&m->bank[m->cpu_bank], asks[m->cpu_bank], m->rules, m->now);
    }
    if ((served & (1u << CPU)) != 0u) {
        m->cpu_waits = false;
        cpu_served = true;
    }
    if ((served & (1u << PORT0)) != 0u) { port_served(m, 0u); }
    if ((served & (1u << PORT1)) != 0u) { port_served(m, 1u); }
    m->is_stepped = true;
    return cpu_served;
}

static void advance(bank_machine_t *m)
{
    m->now++;
    m->is_stepped = false;
}

void bank_open(bank_machine_t *m, unsigned rules)
{
    memset(m, 0, sizeof *m);
    m->rules = rules;
    m->next_trigger = BANK_NEVER;
    m->completed_channel = BANK_CHANNELS;
    for (unsigned i = 0u; i < BANK_COUNT; ++i) {
        m->bank[i].last = NOBODY;
        // far enough back that no cycle follows it.
        m->bank[i].cpu_served_at = BANK_NEVER - 1u;
    }
    for (unsigned port = 0u; port < 2u; ++port) {
        m->port_channel[port] = BANK_CHANNELS;
        m->port_last[port] = BANK_CHANNELS - 1u;
    }
}

static bool is_region(uint8_t region) { return region >= 1u && region <= BANK_COUNT; }

bool bank_channel_set(bank_machine_t *m, unsigned id, const bank_channel_t *config, uint64_t first_trigger)
{
    if (id >= BANK_CHANNELS || first_trigger < m->now) { return false; }
    if (config != NULL && (config->xacts_per_block == 0u || config->fifo_xacts == 0u ||
                           config->fifo_xacts > BANK_FIFO_XACTS || config->descriptor_words == 0u ||
                           !is_region(config->source) || !is_region(config->destination) ||
                           !is_region(config->descriptors))) {
        return false;
    }
    bank_channel_state_t *c = &m->channel[id];
    const bank_channel_state_t before = *c;
    memset(c, 0, sizeof *c);
    c->blocks = before.blocks;
    c->xacts = before.xacts;
    c->triggers_lost = before.triggers_lost;
    m->channels_busy &= ~(1u << id);
    m->channels_waiting &= ~(1u << id);
    m->channels_completed &= ~(1u << id);
    for (unsigned port = 0u; port < 2u; ++port) {
        if (m->port_channel[port] == id) { m->port_channel[port] = BANK_CHANNELS; }
    }
    if (config != NULL) {
        c->config = *config;
        // a trigger in a cycle the banks have already served would never be seen.
        c->next_trigger = first_trigger == m->now && m->is_stepped ? first_trigger + 1u : first_trigger;
        if (config->period_cyc != BANK_ARMED) { m->channels_waiting |= 1u << id; }
    }
    find_next_trigger(m);
    return true;
}

static bool interrupt_is_due(const bank_machine_t *m, const bank_interrupts_t *interrupts)
{
    return interrupts != NULL &&
           ((m->channels_completed & interrupts->channels) != 0u || m->now >= interrupts->alarm_cyc);
}

bool bank_window(bank_machine_t *m, const bank_program_t *program, const uint8_t region[BANK_OBJECTS],
                 bank_interrupts_t *interrupts, uint64_t limit_cyc, bank_window_t *out)
{
    const uint64_t start = m->now;
    bank_window_t result = {0};
    uint32_t at = 0u, iteration = 0u;
    uint64_t ready = m->now;      // the first cycle the next instruction may issue in
    bool load_waiting = false;    // the beat that waits is a load's, which holds every later instruction

    if (program->length == 0u || program->iterations == 0u) { return false; }
    for (unsigned i = 0u; i < BANK_OBJECTS; ++i) {
        if (!is_region(region[i])) { return false; }
    }
    for (;; advance(m)) {
        if (!m->is_stepped) {
            const bool asked = m->cpu_waits;
            const unsigned bank = m->cpu_bank;
            if (step(m)) {
                if (load_waiting) {
                    load_waiting = false;
                    ready = m->now + (program->instr[at].uses_load ? 1u : 0u);
                }
            } else if (asked) {
                result.cpu_wait_cyc[bank]++;
            }
        }
        if (load_waiting || m->now < ready) { continue; }
        if (m->now - start >= limit_cyc) { return false; }
        if (interrupt_is_due(m, interrupts)) {
            const uint32_t cost = interrupts->take(interrupts->context);
            result.interrupt_cyc += cost;
            ready = m->now + cost;
            if (cost > 0u) { continue; }
        }
        // the window closes in the cycle an instruction after the last one could issue. a store that still waits is served after it.
        if (iteration == program->iterations) { break; }
        const bank_instr_t *instr = &program->instr[at];
        const bool is_access = instr->kind == BANK_LOAD || instr->kind == BANK_STORE;
        if (is_access && m->cpu_waits) { continue; }
        ready = m->now + (instr->kind == BANK_BRANCH ? 2u : 1u);
        if (is_access) {
            m->cpu_waits = true;
            load_waiting = instr->kind == BANK_LOAD;
            m->cpu_bank = region[instr->object] - 1u;
        }
        if (++at == program->length) {
            at = 0u;
            iteration++;
        }
    }
    result.window_cyc = m->now - start;
    *out = result;
    return true;
}

static uint64_t cycles_until(uint64_t when, uint64_t now) { return when > now ? when - now : 0u; }

static bool same_channel(const bank_channel_state_t *a, uint64_t a_now, const bank_channel_state_t *b, uint64_t b_now,
                         bool is_waiting)
{
    if (a->to_read != b->to_read || a->to_write != b->to_write || a->to_fetch != b->to_fetch ||
        a->fifo_used != b->fifo_used || a->has_remembered != b->has_remembered ||
        (is_waiting && a->next_trigger - a_now != b->next_trigger - b_now) ||
        a->config.xacts_per_block != b->config.xacts_per_block || a->config.period_cyc != b->config.period_cyc ||
        a->config.fifo_xacts != b->config.fifo_xacts || a->config.descriptor_words != b->config.descriptor_words ||
        a->config.source != b->config.source || a->config.destination != b->config.destination ||
        a->config.descriptors != b->config.descriptors) {
        return false;
    }
    for (unsigned i = 0u; i < a->fifo_used; ++i) {
        if (cycles_until(a->writable_at[(a->fifo_head + i) % BANK_FIFO_XACTS], a_now) !=
            cycles_until(b->writable_at[(b->fifo_head + i) % BANK_FIFO_XACTS], b_now)) {
            return false;
        }
    }
    return true;
}

bool bank_same_state(const bank_machine_t *a, const bank_machine_t *b)
{
    if (a->is_stepped != b->is_stepped || a->rules != b->rules || a->cpu_waits != b->cpu_waits ||
        (a->cpu_waits && a->cpu_bank != b->cpu_bank) || a->channels_busy != b->channels_busy ||
        a->channels_waiting != b->channels_waiting) {
        return false;
    }
    for (unsigned port = 0u; port < 2u; ++port) {
        if (a->port_channel[port] != b->port_channel[port] || a->port_last[port] != b->port_last[port]) { return false; }
    }
    for (unsigned i = 0u; i < BANK_COUNT; ++i) {
        if (a->bank[i].last != b->bank[i].last || a->bank[i].is_turning != b->bank[i].is_turning ||
            (a->bank[i].cpu_served_at == a->now) != (b->bank[i].cpu_served_at == b->now)) {
            return false;
        }
    }
    for (unsigned id = 0u; id < BANK_CHANNELS; ++id) {
        if (!same_channel(&a->channel[id], a->now, &b->channel[id], b->now, (a->channels_waiting >> id & 1u) != 0u)) {
            return false;
        }
    }
    return true;
}

// blocks that ended since the state the channels are compared with. a pattern of more blocks than this is stepped through.
#define PATTERN_BLOCKS 4096u

typedef struct {
    bank_machine_t from;
    uint32_t blocks, limit;     // the pattern starts again from the current state every time blocks reaches limit
    struct { uint64_t after_cyc; uint8_t channel; } ended[PATTERN_BLOCKS];
} pattern_t;

// call the handlers that are due up to and including last, during which no block ends.
static void take_interrupts(bank_machine_t *m, bank_interrupts_t *interrupts, uint64_t last, uint64_t *handler_ends)
{
    while (interrupts != NULL) {
        uint64_t when = (m->channels_completed & interrupts->channels) != 0u ? m->now : interrupts->alarm_cyc;
        if (when < m->now) { when = m->now; }
        if (when < *handler_ends) { when = *handler_ends; }
        if (when > last) { return; }
        m->now = when;
        *handler_ends = when + interrupts->take(interrupts->context);
    }
}

// repeat the pattern until less than one of it fits before until.
static void repeat(bank_machine_t *m, const pattern_t *pattern, uint64_t until, bank_interrupts_t *interrupts,
                   uint64_t *handler_ends)
{
    const uint64_t length = m->now - pattern->from.now, start = m->now;
    const uint64_t times = (until - start) / length, skipped = times * length;

    for (uint64_t i = 0u; i < times; ++i) {
        // with no handler on a block the ends of the blocks only set bits that are already set.
        for (uint32_t k = 0u; k < pattern->blocks && interrupts != NULL && interrupts->channels != 0u; ++k) {
            const uint64_t ends = start + i * length + pattern->ended[k].after_cyc;
            take_interrupts(m, interrupts, ends - 1u, handler_ends);
            m->now = ends;
            m->channels_completed |= 1u << pattern->ended[k].channel;
        }
    }
    take_interrupts(m, interrupts, start + skipped - 1u, handler_ends);
    m->now = start + skipped;
    m->next_trigger = m->next_trigger == BANK_NEVER ? BANK_NEVER : m->next_trigger + skipped;
    for (unsigned id = 0u; id < BANK_CHANNELS; ++id) {
        bank_channel_state_t *c = &m->channel[id];
        const bank_channel_state_t *before = &pattern->from.channel[id];
        c->blocks += times * (c->blocks - before->blocks);
        c->xacts += times * (c->xacts - before->xacts);
        c->triggers_lost += times * (c->triggers_lost - before->triggers_lost);
        c->next_trigger += skipped;
        for (unsigned i = 0u; i < BANK_FIFO_XACTS; ++i) { c->writable_at[i] += skipped; }
    }
}

// note the block that just ended. returns whether the channels are back in the state the pattern started from.
static bool pattern_repeats(pattern_t *pattern, const bank_machine_t *m)
{
    if (pattern->limit > 0u) {
        pattern->ended[pattern->blocks].after_cyc = m->now - pattern->from.now;
        pattern->ended[pattern->blocks].channel = m->completed_channel;
        pattern->blocks++;
        if (bank_same_state(m, &pattern->from)) { return true; }
    }
    if (pattern->blocks == pattern->limit) {
        pattern->from = *m;
        pattern->blocks = 0u;
        pattern->limit = pattern->limit == 0u ? 1u : pattern->limit < PATTERN_BLOCKS ? 2u * pattern->limit : PATTERN_BLOCKS;
    }
    return false;
}

void bank_sleep(bank_machine_t *m, uint64_t until, bank_interrupts_t *interrupts, bool skip)
{
    static pattern_t pattern;
    uint64_t handler_ends = m->now;
    bool looks_for_pattern = skip;

    pattern.blocks = 0u;
    pattern.limit = 0u;
    for (;; advance(m)) {
        if (!m->is_stepped) { (void)step(m); }
        if (looks_for_pattern && m->completed_channel < BANK_CHANNELS && m->now < until &&
            pattern_repeats(&pattern, m)) {
            repeat(m, &pattern, until, interrupts, &handler_ends);
            looks_for_pattern = false;
        }
        if (m->now >= until && m->now >= handler_ends) { return; }
        take_interrupts(m, interrupts, m->now, &handler_ends);
        if (skip && m->channels_busy == 0u && !m->cpu_waits) {
            // nothing moves before the next trigger, the next interrupt or the end of the sleep.
            uint64_t next = m->now < until ? until : handler_ends;
            if (m->next_trigger < next) { next = m->next_trigger; }
            if (interrupts != NULL && interrupts->alarm_cyc > m->now && interrupts->alarm_cyc < next) { next = interrupts->alarm_cyc; }
            if (handler_ends > m->now && handler_ends < next) { next = handler_ends; }
            if (next > m->now) { m->now = next - 1u; }
        }
    }
}
