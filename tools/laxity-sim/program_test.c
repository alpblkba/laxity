// the recorded programs in the bank model: the files load whole or not at all, the model and the recorder count the same cycles, and the table of the read loop is what the compiler made.
//
//     program_test DIRECTORY      the directory of the program files

#define _POSIX_C_SOURCE 200809L

#include "part.h"
#include "scenarios.h"

#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int s_failures;

static void check(const char *what, uint64_t got, uint64_t want)
{
    if (got != want) {
        printf("FAIL %s: got %" PRIu64 ", expected %" PRIu64 "\n", what, got, want);
        s_failures++;
    }
}

static bank_recording_t load(const char *directory, const char *name)
{
    char path[512];
    const char *problem = NULL;
    bank_recording_t out = {0};

    (void)snprintf(path, sizeof path, "%s/%s.txt", directory, name);
    if (!bank_recording_load(path, &out, &problem)) {
        printf("FAIL %s: %s\n", path, problem);
        exit(1);
    }
    return out;
}

static void both_count_the_same_cycles(const char *directory)
{
    static const char *const names[] = {
        "read_loop_1024x4", "read_loop_1024x8", "read_loop_16384x1", "read_loop_32768x1", "read_loop_1024x8_o2", "null_probe", "telemetry_push",
    };
    static bank_machine_t machine;

    for (unsigned i = 0u; i < sizeof names / sizeof names[0]; ++i) {
        const uint8_t region[BANK_OBJECTS] = { 1u, 1u, 1u };
        bank_recording_t r = load(directory, names[i]);
        bank_window_t window = {0};
        bank_open(&machine, &vb_part_named(LAXITY_SIM_PART)->bank, BANK_RULES);
        check("a recorded program runs", bank_window(&machine, &r.program, region, NULL, BANK_NEVER, &window), true);
        check(names[i], window.window_cyc, r.quiet_cyc);
        free((void *)r.program.instr);
    }
}

static bool is_the_table(const bank_instr_t *instr)
{
    for (uint32_t i = 0u; i < BANK_READ_LOOP_LENGTH; ++i) {
        const bank_instr_t *t = &bank_read_loop[i];
        const bool is_access = t->kind == BANK_LOAD || t->kind == BANK_STORE;
        if (instr[i].kind != t->kind || instr[i].uses_load != t->uses_load || (is_access && instr[i].object != t->object)) { return false; }
    }
    return true;
}

// 1,024 words are 128 iterations, and the last one of a pass does not take its branch.
static void the_table_is_in_the_recording(const char *directory)
{
    bank_recording_t r = load(directory, "read_loop_1024x8");
    uint32_t found = 0u, runs = 0u, in_a_row = 0u;

    check("the stack is object 0 of the recorded loop", strcmp(r.object[BANK_STACK], "stack"), 0u);
    check("the buffer is object 1 of the recorded loop", strcmp(r.object[BANK_BUFFER], "buffer"), 0u);
    for (uint32_t i = 0u; i + BANK_READ_LOOP_LENGTH <= r.program.length;) {
        const bool is_here = is_the_table(&r.program.instr[i]);
        found += is_here;
        in_a_row += is_here;
        i += is_here ? BANK_READ_LOOP_LENGTH : 1u;
        if (!is_here && in_a_row != 0u) {
            check("iterations of the table in a row", in_a_row, 127u);
            in_a_row = 0u;
            runs++;
        }
    }
    check("passes of the recorded loop", runs, 8u);
    check("iterations of the table in the recorded loop", found, 1016u);
    printf("the table occurs %u times in the recorded read loop, 127 in a row in each of %u passes\n", found, runs);
    free((void *)r.program.instr);
}

static bool loads(const char *path, const char *text, size_t size)
{
    bank_recording_t out;
    const char *problem = NULL;
    FILE *file = fopen(path, "wb");

    if (file == NULL || fwrite(text, 1u, size, file) != size || fclose(file) != 0) {
        printf("FAIL cannot write %s\n", path);
        exit(1);
    }
    if (!bank_recording_load(path, &out, &problem)) {
        check("a refusal says what is wrong", problem != NULL, true);
        return false;
    }
    free((void *)out.program.instr);
    return true;
}

#define HEAD "laxity program 1\nfunction f\narguments 1\nsource 0 f.c\ncompiler c\nflags -O0\nobject stack\nreturned 0\n"

static void a_file_loads_whole_or_not_at_all(const char *directory)
{
    static const char *const bad[] = {
        HEAD "instructions 3\ncycles 3\ncode\n(a)*2\nend\n",            // fewer than it says
        HEAD "instructions 3\ncycles 3\ncode\n(a)*4\nend\n",            // more
        HEAD "instructions 3\ncycles 3\ncode\na a a a\nend\n",
        HEAD "instructions 1\ncycles 1\ncode\nl1\nend\n",               // an object it does not name
        HEAD "instructions 1\ncycles 1\ncode\ns-\nend\n",
        HEAD "instructions 1\ncycles 1\ncode\nx\nend\n",
        HEAD "instructions 1\ncycles 1\ncode\na \nend\n",
        HEAD "instructions 2\ncycles 2\ncode\n(a a\nend\n",             // a repeat that does not close
        HEAD "instructions 2\ncycles 2\ncode\na)*2\nend\n",
        HEAD "instructions 1\ncycles 1\ncode\n(a)*0\nend\n",
        HEAD "instructions 1\ncycles 1\ncode\na\nend\nmore\n",
        HEAD "colour red\ninstructions 1\ncycles 1\ncode\na\nend\n",
        HEAD "instructions 99999999999\ncycles 1\ncode\na\nend\n",
        "laxity program 2\n",
        "",
    };
    static const char good[] = HEAD "instructions 5\ncycles 7\ncode\n(l0 a+)*2 b\nend\n";
    static char text[65536];
    char path[] = "/tmp/laxity-program-XXXXXX", source[512];
    const int handle = mkstemp(path);

    check("a temporary file", handle >= 0, true);
    check("a whole file loads", loads(path, good, sizeof good - 1u), true);
    for (unsigned i = 0u; i < sizeof bad / sizeof bad[0]; ++i) {
        if (loads(path, bad[i], strlen(bad[i]))) {
            printf("FAIL a file that is not whole loads: number %u\n", i);
            s_failures++;
        }
    }
    (void)snprintf(source, sizeof source, "%s/null_probe.txt", directory);
    FILE *file = fopen(source, "rb");
    const size_t size = file == NULL ? 0u : fread(text, 1u, sizeof text, file);
    check("the longest recorded file is read", size > 0u && fclose(file) == 0, true);
    // cut anywhere, not only in half.
    unsigned loaded = 0u;
    for (size_t cut = 0u; cut < size; ++cut) { loaded += loads(path, text, cut); }
    check("cuts of a recorded file that load", loaded, 0u);
    check("the whole of it loads", loads(path, text, size), true);
    (void)remove(path);
}

int main(int argc, char **argv)
{
    if (argc != 2) {
        fprintf(stderr, "usage: program_test DIRECTORY\n");
        return 2;
    }
    both_count_the_same_cycles(argv[1]);
    the_table_is_in_the_recording(argv[1]);
    a_file_loads_whole_or_not_at_all(argv[1]);
    if (s_failures == 0) { printf("program tests ok\n"); }
    return s_failures == 0 ? 0 : 1;
}
