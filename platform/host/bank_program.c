#include "bank.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// tools/laxity-sim/record.py writes the files this reads and describes them in its first lines.

#define LONGEST_FILE    65536u
#define MOST_INSTR      (1u << 22)
#define DEEPEST         16u

// a decimal number up to max that ends at a space or at the end of the text, or false.
static bool number(const char **at, uint64_t max, uint64_t *out)
{
    const char *p = *at;
    uint64_t value = 0u;

    if (*p < '0' || *p > '9') { return false; }
    for (; *p >= '0' && *p <= '9'; ++p) {
        value = value * 10u + (uint64_t)(*p - '0');
        if (value > max) { return false; }
    }
    *at = p;
    *out = value;
    return true;
}

static bool numbers(const char *p)
{
    uint64_t value;

    while (number(&p, UINT32_MAX, &value)) {
        if (*p == '\0') { return true; }
        if (*p++ != ' ') { return false; }
    }
    return false;
}

// one instruction, as the table in record.py spells it.
static bool instruction(const char **at, uint32_t objects, bank_instr_t *out)
{
    const char *p = *at;
    const char kind = *p++;

    *out = (bank_instr_t){ BANK_ALU, BANK_NOWHERE, false };
    if (kind == 'b') {
        out->kind = BANK_BRANCH;
    } else if (kind == 'l' || kind == 's') {
        out->kind = kind == 'l' ? BANK_LOAD : BANK_STORE;
        if (*p >= '0' && (uint32_t)(*p - '0') < objects) {
            out->object = (uint8_t)(*p - '0');
        } else if (*p != '-' || kind == 's') {
            return false;
        }
        p++;
    } else if (kind != 'a') {
        return false;
    }
    if (*p == '+') {
        out->uses_load = true;
        p++;
    }
    *at = p;
    return true;
}

static const char *code(const char *p, uint32_t objects, bank_instr_t *instr, uint32_t length)
{
    uint32_t start[DEEPEST], depth = 0u, n = 0u;

    for (;;) {
        while (*p == '(') {
            if (depth == DEEPEST) { return "its repeats are nested too deep"; }
            start[depth++] = n;
            p++;
        }
        if (n == length) { return "it holds more instructions than it says"; }
        if (!instruction(&p, objects, &instr[n])) { return "it holds an instruction that is none"; }
        n++;
        while (*p == ')') {
            uint64_t times;
            p++;
            if (depth == 0u || *p++ != '*' || !number(&p, MOST_INSTR, &times) || times == 0u) { return "it holds a repeat that is none"; }
            const uint32_t from = start[--depth], once = n - from;
            if ((times - 1u) * once > length - n) { return "it holds more instructions than it says"; }
            for (uint64_t i = 1u; i < times; ++i, n += once) { memcpy(&instr[n], &instr[from], once * sizeof *instr); }
        }
        if (*p == '\0') { break; }
        if (*p++ != ' ') { return "its instructions are not apart"; }
    }
    return depth != 0u || n != length ? "it holds fewer instructions than it says" : NULL;
}

// the value of a line that starts with this key, or NULL.
static const char *value_of(const char *line, const char *key)
{
    const size_t length = strlen(key);

    return strncmp(line, key, length) == 0 && line[length] == ' ' && line[length + 1u] != '\0' ? line + length + 1u : NULL;
}

// the lines come in one order, and a line that is missing, twice or unknown is where the next one was expected.
static const char *parse(char *text, bank_recording_t *out, bank_instr_t **instr)
{
    static const char *const kept_for_people[] = { "function", "arguments", "source", "compiler", "flags" };
    uint64_t length = 0u;
    char *next = text, *line;
    const char *value;

#define NEXT_LINE() (line = next, next = strchr(next, '\n'), next == NULL ? false : (*next++ = '\0', true))
    if (!NEXT_LINE() || strcmp(line, "laxity program 1") != 0) { return "it is not a program file of version 1"; }
    if (!NEXT_LINE()) { return "it is cut off"; }
    for (unsigned i = 0u; i < sizeof kept_for_people / sizeof kept_for_people[0]; ++i) {
        const bool can_repeat = strcmp(kept_for_people[i], "source") == 0;
        if (value_of(line, kept_for_people[i]) == NULL) { return "a line of its header is missing or unknown"; }
        do {
            if (!NEXT_LINE()) { return "it is cut off"; }
        } while (can_repeat && value_of(line, kept_for_people[i]) != NULL);
    }
    while ((value = value_of(line, "object")) != NULL) {
        if (out->program.objects == BANK_OBJECTS) { return "it has too many objects"; }
        if (strlen(value) >= sizeof out->object[0]) { return "the name of an object is too long"; }
        strcpy(out->object[out->program.objects++], value);
        if (!NEXT_LINE()) { return "it is cut off"; }
    }
    if ((value = value_of(line, "returned")) == NULL || !numbers(value)) { return "it does not say what the function returned"; }
    if (!NEXT_LINE()) { return "it is cut off"; }
    if ((value = value_of(line, "instructions")) == NULL || !number(&value, MOST_INSTR, &length) || *value != '\0' || length == 0u) {
        return "it does not say how many instructions it holds";
    }
    if (!NEXT_LINE()) { return "it is cut off"; }
    if ((value = value_of(line, "cycles")) == NULL || !number(&value, UINT32_MAX, &out->quiet_cyc) || *value != '\0') {
        return "it does not say how many cycles it takes";
    }
    if (!NEXT_LINE() || strcmp(line, "code") != 0 || !NEXT_LINE()) { return "it has no code"; }
    const char *instructions = line;
    if (!NEXT_LINE() || strcmp(line, "end") != 0 || *next != '\0') { return "it does not end where it should"; }
#undef NEXT_LINE
    *instr = malloc(length * sizeof **instr);
    if (*instr == NULL) { return "there is no memory for it"; }
    out->program.length = (uint32_t)length;
    return code(instructions, out->program.objects, *instr, (uint32_t)length);
}

bool bank_recording_load(const char *path, bank_recording_t *out, const char **problem)
{
    static char text[LONGEST_FILE + 1u];
    bank_recording_t read = { .program.iterations = 1u };
    bank_instr_t *instr = NULL;
    FILE *file = fopen(path, "rb");

    if (file == NULL) {
        *problem = "it cannot be opened";
        return false;
    }
    const size_t size = fread(text, 1u, LONGEST_FILE, file);
    const bool is_whole = ferror(file) == 0 && size < LONGEST_FILE;
    (void)fclose(file);
    text[size] = '\0';
    *problem = !is_whole ? "it cannot be read, or it is 64 KiB or longer" : strlen(text) != size ? "it holds a zero byte" : parse(text, &read, &instr);
    if (*problem != NULL) {
        free(instr);
        return false;
    }
    read.program.instr = instr;
    *out = read;
    return true;
}
