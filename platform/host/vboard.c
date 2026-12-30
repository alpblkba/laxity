#include "vboard.h"

#include <stddef.h>
#include <string.h>

typedef struct {
    bool is_set;
    vb_channel_t channel;       // as it was asked for, before any fault
    void (*handler)(uint8_t id);
    uint32_t handler_cost_cyc;
} channel_t;

static struct {
    bank_machine_t machine;
    bank_interrupts_t interrupts;
    vb_config_t config;
    channel_t channel[BANK_CHANNELS];
    uint32_t counter_at_open;
    uint32_t object_addr[BANK_OBJECTS];
    bool is_in_handler;
    vb_fault_kind_t fault;
    uint8_t fault_target;
    uint64_t fault_from;
    vb_truth_t truth;
} s_board;

uint32_t qos_cyc_now(void) { return s_board.counter_at_open + (uint32_t)s_board.machine.now; }

uint32_t qos_cyc_delta(uint32_t start, uint32_t end) { return end - start; }

bool qos_cyc_wrapped(uint32_t start, uint32_t end) { return end < start; }

const qos_mem_region_t *qos_mem_region(uint8_t id)
{
    const vb_part_t *part = s_board.config.part;

    return part != NULL && id >= 1u && id <= part->bank.banks ? &part->regions[id - 1u] : NULL;
}

uint8_t vb_region_of(uint32_t address)
{
    const vb_part_t *part = s_board.config.part;

    for (uint32_t i = 0u; part != NULL && i < part->bank.banks; ++i) {
        if (address - part->regions[i].base < part->regions[i].size) { return part->regions[i].id; }
    }
    return 0u;
}

static bool has_channel(uint8_t id) { return s_board.config.part != NULL && bank_has_channel(&s_board.config.part->bank, id); }

static bool fault_is_active(vb_fault_kind_t kind, uint8_t target)
{
    return s_board.fault == kind && s_board.fault_target == target && s_board.truth.window >= s_board.fault_from;
}

// the bytes of one block have to lie in one region.
static uint8_t region_of_block(uint32_t address, uint32_t bytes)
{
    const uint8_t region = vb_region_of(address);
    return region != 0u && region == vb_region_of(address + bytes - 1u) ? region : 0u;
}

// whether one end of a channel is a peripheral, which is one register, or a region that holds the whole block.
static bool to_end(uint32_t address, uint32_t bytes, uint8_t *region)
{
    *region = VB_IS_PERIPHERAL(address) ? BANK_PERIPHERAL : region_of_block(address, bytes);
    return VB_IS_PERIPHERAL(address) || *region != 0u;
}

static bool to_bank_channel(uint8_t id, const vb_channel_t *c, bank_channel_t *out)
{
    uint8_t source, destination;

    if ((c->width != 1u && c->width != 2u && c->width != 4u) || c->block_bytes == 0u || c->block_bytes % c->width != 0u ||
        c->request_bytes % c->width != 0u || !to_end(c->source, c->block_bytes, &source) || !to_end(c->destination, c->block_bytes, &destination)) {
        return false;
    }
    *out = (bank_channel_t){
        .xacts_per_block = c->block_bytes / c->width,
        .xacts_per_request = c->request_bytes / c->width,
        .period_cyc = c->period_cyc,
        .width = c->width,
        .descriptor_words = c->descriptor_words,
        .source = source,
        .destination = destination,
        .descriptors = region_of_block(c->descriptors, c->descriptor_words * 4u),
    };
    if (fault_is_active(VB_FAULT_CHANNEL_SILENT, id)) { out->period_cyc = BANK_ARMED; }
    if (fault_is_active(VB_FAULT_CHANNEL_FAST, id) && c->period_cyc != 0u && c->period_cyc != BANK_ARMED) {
        out->period_cyc = c->period_cyc / 2u;
    }
    return true;
}

// whether the interrupts leave the CPU some of its time. a block takes at least one cycle per transaction, whatever triggers it.
static bool interrupts_fit(void)
{
    uint64_t parts = 0u;    // of a million

    if (s_board.config.tick_period_cyc != 0u) {
        parts += (uint64_t)s_board.config.tick_cost_cyc * 1000000u / s_board.config.tick_period_cyc;
    }
    for (unsigned id = 0u; id < BANK_CHANNELS; ++id) {
        const channel_t *c = &s_board.channel[id];
        if (!c->is_set || c->handler == NULL) { continue; }
        const uint32_t xacts = c->channel.block_bytes / c->channel.width;
        uint64_t period = c->channel.period_cyc;
        if (s_board.fault == VB_FAULT_CHANNEL_FAST && s_board.fault_target == id) { period /= 2u; }
        if (c->channel.request_bytes != 0u) { period *= c->channel.block_bytes / c->channel.request_bytes; }
        parts += (uint64_t)c->handler_cost_cyc * 1000000u / (period > xacts ? period : xacts);
    }
    return parts < 1000000u;
}

static uint32_t take_interrupt(void *context)
{
    (void)context;
    if (s_board.machine.now >= s_board.interrupts.alarm_cyc) {
        s_board.interrupts.alarm_cyc += s_board.config.tick_period_cyc;
        return s_board.config.tick_cost_cyc;
    }
    for (uint8_t id = 0u; id < BANK_CHANNELS; ++id) {
        if ((s_board.machine.channels_completed & s_board.interrupts.channels & (1u << id)) != 0u) {
            s_board.machine.channels_completed &= ~(1u << id);
            s_board.is_in_handler = true;
            s_board.channel[id].handler(id);
            s_board.is_in_handler = false;
            return s_board.channel[id].handler_cost_cyc;
        }
    }
    return 0u;
}

bool vb_open(const vb_config_t *config)
{
    memset(&s_board, 0, sizeof s_board);
    s_board.config = *config;
    for (unsigned i = 0u; i < BANK_OBJECTS; ++i) {
        if (config->object_addr[i] != 0u && vb_region_of(config->object_addr[i]) == 0u) { return false; }
        s_board.object_addr[i] = config->object_addr[i];
    }
    if (!interrupts_fit()) { return false; }
    // any odd multiplier spreads neighbouring seeds over the counter.
    s_board.counter_at_open = config->seed * 2654435769u;
    s_board.interrupts.take = take_interrupt;
    s_board.interrupts.alarm_cyc = config->tick_period_cyc == 0u ? BANK_NEVER : s_board.counter_at_open % config->tick_period_cyc;
    bank_open(&s_board.machine, &config->part->bank, BANK_RULES);
    return true;
}

static uint64_t first_trigger(uint32_t period_cyc)
{
    return period_cyc == BANK_ARMED ? s_board.machine.now : s_board.machine.now + period_cyc;
}

bool vb_channel_set(uint8_t id, const vb_channel_t *channel)
{
    bank_channel_t bank_channel;

    if (!has_channel(id) || s_board.is_in_handler) { return false; }
    const channel_t before = s_board.channel[id];
    if (channel == NULL) {
        s_board.channel[id].is_set = false;
        return bank_channel_set(&s_board.machine, id, NULL, s_board.machine.now);
    }
    if (!to_bank_channel(id, channel, &bank_channel)) { return false; }
    s_board.channel[id].is_set = true;
    s_board.channel[id].channel = *channel;
    if (!interrupts_fit() ||
        !bank_channel_set(&s_board.machine, id, &bank_channel, first_trigger(bank_channel.period_cyc))) {
        s_board.channel[id] = before;
        return false;
    }
    return true;
}

bool vb_on_block(uint8_t id, void (*handler)(uint8_t id), uint32_t cost_cyc)
{
    if (!has_channel(id) || s_board.is_in_handler) { return false; }
    const channel_t before = s_board.channel[id];
    s_board.channel[id].handler = handler;
    s_board.channel[id].handler_cost_cyc = cost_cyc;
    if (!interrupts_fit()) {
        s_board.channel[id] = before;
        return false;
    }
    // a block that ended before there was a handler has nobody to tell.
    s_board.machine.channels_completed &= ~(1u << id);
    s_board.interrupts.channels = handler == NULL ? s_board.interrupts.channels & ~(1u << id)
                                                  : s_board.interrupts.channels | 1u << id;
    return true;
}

bool vb_object_set(uint8_t object, uint32_t address)
{
    if (object >= BANK_OBJECTS || vb_region_of(address) == 0u) { return false; }
    s_board.object_addr[object] = address;
    return true;
}

uint32_t vb_object_address(uint8_t object)
{
    const uint32_t address = s_board.object_addr[object];

    if (address == 0u || !fault_is_active(VB_FAULT_OBJECT_MOVED, object)) { return address; }
    const uint8_t region = vb_region_of(address);
    const qos_mem_region_t *next = qos_mem_region((uint8_t)(region % s_board.config.part->bank.banks + 1u));
    return next->base + (address - qos_mem_region(region)->base) % next->size;
}

static bool is_channel_fault(vb_fault_kind_t kind) { return kind == VB_FAULT_CHANNEL_FAST || kind == VB_FAULT_CHANNEL_SILENT; }

// a channel that runs while a fault comes or goes changes its rate here. its timer starts again, as when the firmware sets it.
static void restart_channel(uint8_t id)
{
    bank_channel_t channel;

    if (s_board.channel[id].is_set && to_bank_channel(id, &s_board.channel[id].channel, &channel)) {
        (void)bank_channel_set(&s_board.machine, id, &channel, first_trigger(channel.period_cyc));
    }
}

bool vb_link_ready(void) { return !fault_is_active(VB_FAULT_LINK_DOWN, 0u); }

bool vb_fault_set(vb_fault_kind_t kind, uint8_t target, uint64_t first_window)
{
    const vb_fault_kind_t before = s_board.fault;
    const uint8_t target_before = s_board.fault_target;
    const bool was_active = s_board.truth.window >= s_board.fault_from;

    if (s_board.is_in_handler || first_window <= s_board.truth.window) { return false; }
    if (kind == VB_FAULT_OBJECT_MOVED && target < BANK_OBJECTS && s_board.object_addr[target] == 0u) { return false; }
    if (is_channel_fault(kind) ? !has_channel(target) : target >= (kind == VB_FAULT_OBJECT_MOVED ? BANK_OBJECTS : 1u)) { return false; }
    s_board.fault = kind;
    s_board.fault_target = target;
    if (!interrupts_fit()) {
        s_board.fault = before;
        s_board.fault_target = target_before;
        return false;
    }
    s_board.fault_from = first_window;
    if (was_active && is_channel_fault(before)) { restart_channel(target_before); }
    return true;
}

bool vb_run(const bank_program_t *program)
{
    vb_truth_t *truth = &s_board.truth;
    bank_program_t runs = *program;
    bank_window_t window;

    truth->window++;
    if (truth->window == s_board.fault_from && is_channel_fault(s_board.fault)) { restart_channel(s_board.fault_target); }
    if (fault_is_active(VB_FAULT_PROGRAM_LONG, 0u)) { runs.iterations += (runs.iterations + 9u) / 10u; }
    for (unsigned i = 0u; i < BANK_OBJECTS; ++i) {
        truth->object_region[i] = vb_region_of(vb_object_address((uint8_t)i));
    }
    for (unsigned id = 0u; id < BANK_CHANNELS; ++id) {
        truth->blocks[id] = s_board.machine.channel[id].blocks;
        truth->xacts[id] = s_board.machine.channel[id].xacts;
        truth->lost[id] = s_board.machine.channel[id].triggers_lost;
    }
    truth->start_cyc = s_board.machine.now;
    truth->fault = truth->window >= s_board.fault_from ? s_board.fault : VB_FAULT_NONE;
    if (!bank_window(&s_board.machine, &runs, truth->object_region, &s_board.interrupts, UINT32_MAX, &window)) { return false; }
    for (unsigned id = 0u; id < BANK_CHANNELS; ++id) {
        truth->blocks[id] = s_board.machine.channel[id].blocks - truth->blocks[id];
        truth->xacts[id] = s_board.machine.channel[id].xacts - truth->xacts[id];
        truth->lost[id] = s_board.machine.channel[id].triggers_lost - truth->lost[id];
    }
    truth->length_cyc = window.window_cyc;
    truth->interrupt_cyc = window.interrupt_cyc;
    memcpy(truth->cpu_wait_cyc, window.cpu_wait_cyc, sizeof truth->cpu_wait_cyc);
    return true;
}

void vb_sleep(uint32_t cycles)
{
    bank_sleep(&s_board.machine, s_board.machine.now + cycles, &s_board.interrupts, true);
}

const vb_truth_t *vb_truth(void) { return &s_board.truth; }
