#include "bank.h"

#include <string.h>

// the requesters of a bank, with the ports of the controllers in their order behind the CPU. a bank nobody has used yet behaves as if it had served the CPU.
enum { CPU, PORT0, NOBODY = PORT0 + BANK_MAX_PORTS };

static inline unsigned lowest_bit(uint32_t bits) { return (unsigned)__builtin_ctz(bits); }

// the requester a round robin after last serves, with one bit of asks per requester and at least one set.
static inline unsigned next_served(unsigned last, unsigned asks)
{
    const unsigned behind = asks & ~((2u << last) - 1u);
    return lowest_bit(behind != 0u ? behind : asks);
}

static inline unsigned arbitrate(bank_state_t *bank, unsigned asks, unsigned rules, uint64_t now)
{
    unsigned next;

    if (bank->is_turning) {
        bank->is_turning = false;
        next = CPU;
    } else if ((asks & (1u << CPU)) != 0u && (rules & BANK_KEEP_GRANT) != 0u && bank->cpu_served_at + 1u == now) {
        next = CPU;
    } else {
        next = next_served(bank->last, asks);
        // the bank stays with a DMA port it served last, so the CPU pays the idle cycle however long ago that was. paying it only right after the port was served leaves a victim that rarely accesses the descriptor page's bank about one cycle per block too cheap.
        if (next == CPU && (rules & BANK_IDLE_CYCLE) != 0u && bank->last != CPU) {
            bank->is_turning = true;
            return NOBODY;
        }
    }
    bank->last = (uint8_t)next;
    if (next == CPU) { bank->cpu_served_at = now; }
    return next;
}

// a trigger is taken: the next transactions of the block may be read, or of a new one when the last has ended.
static inline void release(bank_machine_t *m, unsigned id)
{
    bank_channel_state_t *c = &m->channel[id];

    if (c->to_write == 0u) {
        c->to_request = c->config.xacts_per_block;
        c->to_write = c->config.xacts_per_block;
        c->to_fetch = c->config.descriptor_words;
    }
    c->to_read = c->config.xacts_per_request == 0u ? c->config.xacts_per_block : c->config.xacts_per_request;
    c->to_request -= c->to_read;
    m->channels_busy |= 1u << id;
}

// the channel has read what was released, and what comes next is up to the triggers.
static inline void read_on(bank_machine_t *m, unsigned id)
{
    bank_channel_state_t *c = &m->channel[id];

    if (c->config.period_cyc == 0u || c->has_remembered) {
        c->has_remembered = false;
        release(m, id);
    }
}

static void find_next_trigger(bank_machine_t *m)
{
    m->next_trigger = BANK_NEVER;
    for (uint32_t left = m->channels_waiting; left != 0u; left &= left - 1u) {
        const uint64_t next = m->channel[lowest_bit(left)].next_trigger;
        if (next < m->next_trigger) { m->next_trigger = next; }
    }
}

static void take_triggers(bank_machine_t *m)
{
    for (uint32_t left = m->channels_waiting; left != 0u; left &= left - 1u) {
        const unsigned id = lowest_bit(left);
        bank_channel_state_t *c = &m->channel[id];
        if (c->next_trigger != m->now) { continue; }
        // between two requests of a block there is nothing left to read, and between two blocks nothing left at all.
        if (c->to_read == 0u && (c->to_request > 0u || (m->channels_busy & (1u << id)) == 0u)) {
            release(m, id);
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

static inline bool port_has_beat(const bank_channel_state_t *c, unsigned port, uint64_t now)
{
    if (port % 2u == 0u) { return c->to_read > 0u && c->fifo_used < c->fifo_xacts; }
    return c->to_write == 0u || (c->fifo_used > 0u && c->writable_at[c->fifo_head] <= now);
}

// a port offers one beat until it is served, and only then looks for the next channel that has one.
static inline bool port_offers(bank_machine_t *m, unsigned port)
{
    if (m->port_channel[port] < BANK_CHANNELS) { return true; }
    // the busy channels of the port's controller with the one after the last served in bit 0.
    const unsigned base = port / 2u * BANK_PER_CONTROLLER, first = m->port_last[port] + 1u;
    const uint32_t busy = m->channels_busy >> base & 0xFFFFu;
    uint32_t left = (busy >> first | busy << (BANK_PER_CONTROLLER - first)) & 0xFFFFu;
    for (; left != 0u; left &= left - 1u) {
        const unsigned id = base + (first + lowest_bit(left)) % BANK_PER_CONTROLLER;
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

    m->port_last[port] = (uint8_t)(id % BANK_PER_CONTROLLER);
    m->port_channel[port] = BANK_CHANNELS;
    if (port % 2u == 0u) {
        c->writable_at[(c->fifo_head + c->fifo_used) % BANK_FIFO_XACTS] = m->now + m->part->write_latency_cyc;
        c->fifo_used++;
        if (--c->to_read == 0u && c->to_request > 0u) { read_on(m, id); }
    } else if (c->to_write > 0u) {
        c->fifo_head = (uint8_t)((c->fifo_head + 1u) % BANK_FIFO_XACTS);
        c->fifo_used--;
        c->xacts++;
        if (--c->to_write == 0u) {
            c->blocks++;
            m->channels_completed |= 1u << id;
            m->completed_now |= 1u << id;
        } else if (c->fifo_used == 0u && c->to_read == 0u) {
            m->channels_busy &= ~(1u << id);
        }
    } else if (--c->to_fetch == 0u) {
        m->channels_busy &= ~(1u << id);
        read_on(m, id);
    }
}

// the banks serve the cycle now names. returns whether the CPU's beat was served.
static inline bool step(bank_machine_t *m)
{
    uint8_t asks[BANK_MAX_BANKS] = {0};
    uint32_t banks_asked = 0u, served = 0u;

    m->completed_now = 0u;
    if (m->now == m->next_trigger) { take_triggers(m); }
    if (m->channels_busy != 0u) {
        for (unsigned port = 0u; port < 2u * m->part->controllers; ++port) {
            if (!port_offers(m, port)) { continue; }
            const bank_channel_state_t *c = &m->channel[m->port_channel[port]];
            const unsigned region = port % 2u == 0u ? c->config.source : c->to_write > 0u ? c->config.destination : c->config.descriptors;
            if (region == BANK_PERIPHERAL) {
                served |= 1u << (PORT0 + port);
                continue;
            }
            asks[region - 1u] |= (uint8_t)(1u << (PORT0 + port));
            banks_asked |= 1u << (region - 1u);
        }
    }
    if (m->cpu_waits) {
        asks[m->cpu_bank] |= 1u << CPU;
        banks_asked |= 1u << m->cpu_bank;
    }
    for (; banks_asked != 0u; banks_asked &= banks_asked - 1u) {
        const unsigned bank = lowest_bit(banks_asked);
        served |= 1u << arbitrate(&m->bank[bank], asks[bank], m->rules, m->now);
    }
    m->is_stepped = true;
    // the ports are served after every bank has chosen, since a served read may not feed a write in the same cycle.
    for (uint32_t left = served >> PORT0 & ((1u << BANK_MAX_PORTS) - 1u); left != 0u; left &= left - 1u) { port_served(m, lowest_bit(left)); }
    if ((served & (1u << CPU)) == 0u) { return false; }
    m->cpu_waits = false;
    return true;
}

static void advance(bank_machine_t *m)
{
    m->now++;
    m->is_stepped = false;
}

void bank_open(bank_machine_t *m, const bank_part_t *part, unsigned rules)
{
    memset(m, 0, sizeof *m);
    m->part = part;
    m->rules = rules;
    m->next_trigger = BANK_NEVER;
    for (unsigned i = 0u; i < BANK_MAX_BANKS; ++i) {
        // far enough back that no cycle follows it.
        m->bank[i].cpu_served_at = BANK_NEVER - 1u;
    }
    for (unsigned port = 0u; port < BANK_MAX_PORTS; ++port) {
        m->port_channel[port] = BANK_CHANNELS;
        m->port_last[port] = BANK_PER_CONTROLLER - 1u;
    }
}

static bool is_region(const bank_part_t *part, uint8_t region) { return region >= 1u && region <= part->banks; }

bool bank_has_channel(const bank_part_t *part, unsigned id)
{
    return id / BANK_PER_CONTROLLER < part->controllers &&
           id % BANK_PER_CONTROLLER < part->controller[id / BANK_PER_CONTROLLER].channels;
}

bool bank_channel_set(bank_machine_t *m, unsigned id, const bank_channel_t *config, uint64_t first_trigger)
{
    if (!bank_has_channel(m->part, id) || first_trigger < m->now) { return false; }
    if (config != NULL && (config->xacts_per_block == 0u || config->descriptor_words == 0u ||
                           (config->width != 1u && config->width != 2u && config->width != 4u) ||
                           (config->xacts_per_request != 0u && config->xacts_per_block % config->xacts_per_request != 0u) ||
                           config->source > m->part->banks || config->destination > m->part->banks ||
                           !is_region(m->part, config->descriptors))) {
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
    for (unsigned port = 0u; port < BANK_MAX_PORTS; ++port) {
        if (m->port_channel[port] == id) { m->port_channel[port] = BANK_CHANNELS; }
    }
    if (config != NULL) {
        c->config = *config;
        c->fifo_xacts = m->part->controller[id / BANK_PER_CONTROLLER].fifo_bytes[id % BANK_PER_CONTROLLER] / config->width;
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

bool bank_window(bank_machine_t *m, const bank_program_t *program, const uint8_t *region,
                 bank_interrupts_t *interrupts, uint64_t limit_cyc, bank_window_t *out)
{
    const uint64_t start = m->now;
    bank_window_t result = {0};
    uint32_t at = 0u, iteration = 0u;
    uint64_t ready = m->now;      // the first cycle the next instruction may issue in
    bool load_waiting = false;    // the beat that waits is a load's, which holds every later instruction

    if (program->length == 0u || program->iterations == 0u || program->objects > BANK_OBJECTS) { return false; }
    for (unsigned i = 0u; i < program->objects; ++i) {
        if (!is_region(m->part, region[i])) { return false; }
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
        const bool is_access = (instr->kind == BANK_LOAD || instr->kind == BANK_STORE) && instr->object != BANK_NOWHERE;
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
        // a load that waits for no bank delays an instruction that reads its result like any other.
        if (instr->kind == BANK_LOAD && !is_access && program->instr[at].uses_load) { ready++; }
    }
    result.window_cyc = m->now - start;
    *out = result;
    return true;
}

static uint64_t cycles_until(uint64_t when, uint64_t now) { return when > now ? when - now : 0u; }

static bool same_channel(const bank_channel_state_t *a, uint64_t a_now, const bank_channel_state_t *b, uint64_t b_now,
                         bool is_waiting)
{
    if (a->to_request != b->to_request || a->to_read != b->to_read || a->to_write != b->to_write || a->to_fetch != b->to_fetch ||
        a->fifo_used != b->fifo_used || a->has_remembered != b->has_remembered ||
        (is_waiting && a->next_trigger - a_now != b->next_trigger - b_now) ||
        a->config.xacts_per_block != b->config.xacts_per_block || a->config.xacts_per_request != b->config.xacts_per_request || a->config.period_cyc != b->config.period_cyc ||
        a->config.width != b->config.width || a->config.descriptor_words != b->config.descriptor_words ||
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
    if (a->part != b->part || a->is_stepped != b->is_stepped || a->rules != b->rules || a->cpu_waits != b->cpu_waits ||
        (a->cpu_waits && a->cpu_bank != b->cpu_bank) || a->channels_busy != b->channels_busy ||
        a->channels_waiting != b->channels_waiting) {
        return false;
    }
    for (unsigned port = 0u; port < BANK_MAX_PORTS; ++port) {
        if (a->port_channel[port] != b->port_channel[port] || a->port_last[port] != b->port_last[port]) { return false; }
    }
    for (unsigned i = 0u; i < BANK_MAX_BANKS; ++i) {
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
    struct { uint64_t after_cyc; uint32_t channels; } ended[PATTERN_BLOCKS];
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
            m->channels_completed |= pattern->ended[k].channels;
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
        pattern->ended[pattern->blocks].channels = m->completed_now;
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
        if (looks_for_pattern && m->completed_now != 0u && m->now < until &&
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
