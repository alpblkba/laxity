// runs the read loop or a synthetic stream through the bank model once per line of standard input, so that the Python checks can ask for many cells without a binding.
//
//     bank_cells PART < cells   one line per cell: PROGRAM STACK BUFFER ITERATIONS PHASE RULES, then for every channel ID XACTS REQUEST PERIOD WIDTH WORDS SOURCE DESTINATION DESCRIPTORS
//     bank_cells --program      print the instruction table
//
// PROGRAM is read, file and the path of a program file with two objects, or synthetic and RUNS ACCESSES ARENA STACK SEED as in bank_synthetic_t, whose stream has STREAM_LENGTH instructions.
// the channels are idle when the window opens. PHASE is the cycle of the first trigger, and a channel with a period of 0 starts in cycle 0. each cell prints its simulated window in cycles, its completed blocks and its lost triggers.

#include "part.h"

#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define STREAM_LENGTH 1048576u

static int print_program(void)
{
    static const char *const kinds[] = { "alu", "load", "store", "branch" };
    for (uint32_t i = 0u; i < BANK_READ_LOOP_LENGTH; ++i) {
        const bank_instr_t *instr = &bank_read_loop[i];
        const bool is_access = instr->kind == BANK_LOAD || instr->kind == BANK_STORE;
        printf("%s %s %d\n", kinds[instr->kind],
               !is_access ? "-" : instr->object == BANK_STACK ? "stack" : "buffer", instr->uses_load);
    }
    return 0;
}

// the next number of the line, or false at its end or at anything that is not a number up to max.
static bool next_number(char **rest, uint32_t max, uint32_t *out)
{
    char *end;
    unsigned long long value;

    *rest += strspn(*rest, " ");
    if (**rest < '0' || **rest > '9') { return false; }
    value = strtoull(*rest, &end, 10);
    if (value > max) { return false; }
    *rest = end;
    *out = (uint32_t)value;
    return true;
}

// the program the line opens with, which stays the same stream as long as the line before asked for the same one.
static bool next_program(char **line, bank_program_t *out)
{
    static bank_instr_t stream[STREAM_LENGTH];
    static bank_synthetic_t made;
    bank_synthetic_t want;

    if (strncmp(*line, "read ", 5u) == 0) {
        *line += 5;
        *out = (bank_program_t){ bank_read_loop, BANK_READ_LOOP_LENGTH, 0u, 2u };
        return true;
    }
    if (strncmp(*line, "file ", 5u) == 0) {
        static bank_recording_t recording;
        static char loaded[256];
        const char *problem = "its path is too long", *path = *line + 5;
        const size_t length = strcspn(path, " ");
        if (strlen(loaded) != length || strncmp(loaded, path, length) != 0) {
            if (length < sizeof loaded) {
                free((void *)recording.program.instr);
                recording.program.instr = NULL;
                (void)snprintf(loaded, sizeof loaded, "%.*s", (int)length, path);
            }
            if (length >= sizeof loaded || !bank_recording_load(loaded, &recording, &problem) || recording.program.objects != 2u) {
                fprintf(stderr, "bank_cells: %.*s: %s\n", (int)length, path, problem == NULL ? "it has not two objects" : problem);
                return false;
            }
        }
        *line += 5u + length;
        *out = recording.program;
        return true;
    }
    if (strncmp(*line, "synthetic ", 10u) != 0) { return false; }
    *line += 10;
    if (!next_number(line, UINT32_MAX, &want.runs) || !next_number(line, UINT32_MAX, &want.accesses) ||
        !next_number(line, UINT32_MAX, &want.arena_per_65536) || !next_number(line, UINT32_MAX, &want.stack_per_65536) ||
        !next_number(line, UINT32_MAX, &want.seed)) {
        return false;
    }
    if (memcmp(&want, &made, sizeof want) != 0 && !bank_synthetic(stream, STREAM_LENGTH, &want)) { return false; }
    made = want;
    *out = (bank_program_t){ stream, STREAM_LENGTH, 0u, 2u };
    return true;
}

static bool run_cell(const bank_part_t *part, char *line)
{
    bank_program_t program;
    static bank_machine_t machine;
    uint32_t stack, buffer, iterations, phase, rules, id;
    uint64_t blocks = 0u, lost = 0u;
    bank_window_t window;

    if (!next_program(&line, &program) || !next_number(&line, part->banks, &stack) || !next_number(&line, part->banks, &buffer) ||
        !next_number(&line, UINT32_MAX, &iterations) || !next_number(&line, UINT32_MAX, &phase) ||
        !next_number(&line, BANK_RULES, &rules)) {
        return false;
    }
    bank_open(&machine, part, rules);
    while (next_number(&line, BANK_CHANNELS - 1u, &id)) {
        bank_channel_t channel;
        uint32_t width, words, source, destination, descriptors;
        if (!next_number(&line, UINT32_MAX, &channel.xacts_per_block) || !next_number(&line, UINT32_MAX, &channel.xacts_per_request) ||
            !next_number(&line, UINT32_MAX, &channel.period_cyc) ||
            !next_number(&line, 4u, &width) || !next_number(&line, UINT8_MAX, &words) ||
            !next_number(&line, part->banks, &source) || !next_number(&line, part->banks, &destination) ||
            !next_number(&line, part->banks, &descriptors)) {
            return false;
        }
        channel.width = (uint8_t)width;
        channel.descriptor_words = (uint8_t)words;
        channel.source = (uint8_t)source;
        channel.destination = (uint8_t)destination;
        channel.descriptors = (uint8_t)descriptors;
        if (!bank_channel_set(&machine, id, &channel, channel.period_cyc == 0u ? 0u : phase)) { return false; }
    }
    program.iterations = iterations;
    const uint8_t region[BANK_OBJECTS] = { [BANK_STACK] = (uint8_t)stack, [BANK_BUFFER] = (uint8_t)buffer };
    if (*line != '\n' || !bank_window(&machine, &program, region, NULL, BANK_NEVER, &window)) { return false; }
    for (id = 0u; id < BANK_CHANNELS; ++id) {
        blocks += machine.channel[id].blocks;
        lost += machine.channel[id].triggers_lost;
    }
    printf("%" PRIu64 " %" PRIu64 " %" PRIu64 "\n", window.window_cyc, blocks, lost);
    return true;
}

int main(int argc, char **argv)
{
    char line[512];

    if (argc == 2 && strcmp(argv[1], "--program") == 0) { return print_program(); }
    const vb_part_t *part = argc == 2 ? vb_part_named(argv[1]) : NULL;
    if (part == NULL) {
        fprintf(stderr, "usage: bank_cells PART | --program, with PART the name of a file under platform/host/parts\n");
        return 2;
    }
    while (fgets(line, sizeof line, stdin) != NULL) {
        if (!run_cell(&part->bank, line)) {
            fprintf(stderr, "bank_cells: not a cell the model takes: %s", line);
            return 1;
        }
    }
    return 0;
}
