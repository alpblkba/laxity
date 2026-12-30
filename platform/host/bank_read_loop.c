#include "bank.h"

// the inner loop of qos_read_loop as the firmware is compiled, one entry per instruction. tools/laxity-sim/exam.py compares it with the disassembly when the firmware's ELF is present.

#define LDR_STACK      { BANK_LOAD, BANK_STACK, false }
#define STR_STACK      { BANK_STORE, BANK_STACK, false }
#define LDR_BUFFER     { BANK_LOAD, BANK_BUFFER, false }
#define ALU            { BANK_ALU, BANK_STACK, false }
#define ALU_USES_LOAD  { BANK_ALU, BANK_STACK, true }
#define BRANCH         { BANK_BRANCH, BANK_STACK, false }

// form the address from the index in r3, load the word, add it to the accumulator and store that.
#define LOAD_AND_ADD   LDR_STACK, ALU_USES_LOAD, LDR_BUFFER, LDR_STACK, ALU_USES_LOAD, STR_STACK
// the first word needs no offset added to the index, the other seven do.
#define FIRST_WORD     LDR_STACK, ALU_USES_LOAD, LOAD_AND_ADD
#define LATER_WORD     LDR_STACK, ALU_USES_LOAD, ALU, LOAD_AND_ADD

const bank_instr_t bank_read_loop[BANK_READ_LOOP_LENGTH] = {
    FIRST_WORD, LATER_WORD, LATER_WORD, LATER_WORD,
    LATER_WORD, LATER_WORD, LATER_WORD, LATER_WORD,
    LDR_STACK, ALU_USES_LOAD, STR_STACK,
    LDR_STACK, LDR_STACK, ALU_USES_LOAD, BRANCH,
};
