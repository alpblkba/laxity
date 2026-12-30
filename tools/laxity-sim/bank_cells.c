// runs the read loop through the bank model once per line of standard input, so that the Python checks can ask for many cells without a binding.
//
//     bank_cells < cells     one line per cell: STACK BUFFER DATA DESCRIPTORS XACTS CHANNELS PERIOD ITERATIONS PHASE RULES
//     bank_cells --program   print the instruction table
//
// each cell prints its simulated window in cycles, its completed blocks and its lost triggers.

#include "bank.h"

#include <inttypes.h>
#include <stdio.h>
#include <string.h>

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

int main(int argc, char **argv)
{
    char line[256];

    if (argc == 2 && strcmp(argv[1], "--program") == 0) { return print_program(); }
    if (argc != 1) {
        fprintf(stderr, "usage: bank_cells [--program]\n");
        return 2;
    }
    while (fgets(line, sizeof line, stdin) != NULL) {
        uint32_t v[10];
        char extra;
        bank_result_t result;

        if (sscanf(line, "%" SCNu32 " %" SCNu32 " %" SCNu32 " %" SCNu32 " %" SCNu32 " %" SCNu32 " %" SCNu32
                         " %" SCNu32 " %" SCNu32 " %" SCNu32 " %c",
                   &v[0], &v[1], &v[2], &v[3], &v[4], &v[5], &v[6], &v[7], &v[8], &v[9], &extra) != 10 ||
            v[0] > BANK_COUNT || v[1] > BANK_COUNT || v[2] > BANK_COUNT || v[3] > BANK_COUNT) {
            fprintf(stderr, "bank_cells: not a cell: %s", line);
            return 1;
        }
        const uint8_t region[BANK_OBJECTS] = { (uint8_t)v[0], (uint8_t)v[1], (uint8_t)v[2], (uint8_t)v[3] };
        const bank_requester_t requester = { v[4], v[5], v[6] };
        const bank_program_t program = { bank_read_loop, BANK_READ_LOOP_LENGTH, v[7] };
        if (!bank_run(&program, &requester, region, v[8], v[9], &result)) {
            fprintf(stderr, "bank_cells: the model refuses: %s", line);
            return 1;
        }
        printf("%" PRIu64 " %" PRIu64 " %" PRIu64 "\n", result.window_cyc, result.blocks, result.triggers_lost);
    }
    return 0;
}
