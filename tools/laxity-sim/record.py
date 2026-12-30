#!/usr/bin/env python3
"""record programs for the bank model from compiled code.

    record.py [NAME ...]          write tools/laxity-sim/programs/NAME.txt, all of them without a name
    record.py --into DIR [NAME ...]

it compiles the named sources with arm-none-eabi-gcc and the flags of the firmware's toolchain file, links them into a small image of their own, runs one function in Unicorn as a Cortex-M33 and writes down every instruction as the bank model needs it. the firmware's ELF is never opened, because it holds ST's network, and a source under backend/ is refused.

it needs unicorn 2.1.4 and capstone 5.0.9, in a virtual environment outside the repository. nothing else needs them, because the programs are kept in the tree.

a program file is text. the header has one line for the function, its arguments, the hash of each source, the compiler, the flags, the objects in the order of their numbers, what the function returned, and the number of instructions and of cycles with nothing beside them. then comes the code, and a last line that says end.

    a          an instruction that reaches no bank
    b          a taken branch
    l0 s1      a load from object 0, a store into object 1
    l-         a load from outside every object
    +          after an instruction: it uses the result of the load before it
    ( ... )*8  eight times what the parentheses hold

an instruction that loads or stores several registers is written as that many accesses, and one that loads the program counter only as its loads. those are the timing rules of the bank model, and none is added here.
"""

import hashlib
import operator
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
PROGRAMS = pathlib.Path(__file__).resolve().parent / "programs"
TOOLCHAIN = ROOT / "firmware/stm32u585/cmake/gcc-arm-none-eabi.cmake"
GCC = "arm-none-eabi-gcc"

# the image and the objects of a recording. the addresses only tell the objects apart, because a program names an object and the testbed says which bank it is in.
CODE, DATA, STACK, INPUT, CYCCNT = 0x08000000, 0x20000000, 0x30000000, 0x38000000, 0xE0001004
CODE_SIZE, DATA_SIZE, STACK_SIZE, INPUT_SIZE = 0x10000, 0x10000, 0x4000, 0x40000
RETURN = CODE + CODE_SIZE - 0x100

STACK_OBJECT = ("stack", STACK, STACK_SIZE)
INCLUDES = ["include", "bench/kernels", "platform/cortex-m33"]
LONGEST_FILE = 64 * 1024


def read_loop(words, passes, optimise="-O0"):
    return {"sources": ["bench/kernels/read_loop.c"], "function": "qos_read_loop", "arguments": [INPUT, words, passes],
            "optimise": optimise, "objects": [STACK_OBJECT, ("buffer", INPUT, words * 4)]}


# name: what is compiled and run. an argument is a number, and `returned` is where the function leaves what it returns, as an address and a number of words, when that is not r0.
RECORDINGS = {
    "read_loop_1024x4": read_loop(1024, 4),
    "read_loop_1024x8": read_loop(1024, 8),
    "read_loop_16384x1": read_loop(16384, 1),
    "read_loop_32768x1": read_loop(32768, 1),
    "read_loop_1024x8_o2": read_loop(1024, 8, "-O2"),
    # the structure it returns is at the address in r0. its samples and the ring are the image's data.
    "null_probe": {"sources": ["bench/kernels/null_probe.c", "runtime/telemetry.c", "platform/cortex-m33/counters_dwt.c"],
                   "function": "qos_null_probe_run", "arguments": [INPUT], "returned": (INPUT, 5),
                   "objects": [STACK_OBJECT, ("result", INPUT, 20), ("data", DATA, DATA_SIZE)]},
    "telemetry_push": {"sources": ["runtime/telemetry.c"], "function": "qos_telemetry_push", "arguments": [INPUT],
                       "objects": [STACK_OBJECT, ("record", INPUT, 32), ("ring", DATA, DATA_SIZE)]},
}


def toolchain_flags(optimise):
    text = TOOLCHAIN.read_text()
    target = re.search(r'set\(TARGET_FLAGS "([^"]*)"\)', text).group(1)
    common = re.search(r'set\(CMAKE_C_FLAGS "\$\{CMAKE_C_FLAGS\} (-Wall[^"]*)"\)', text).group(1)
    debug = re.search(r'set\(CMAKE_C_FLAGS_DEBUG "([^"]*)"\)', text).group(1)
    assert "-O0" in debug.split()
    # the C standard is the one CMakeLists.txt asks for.
    return target.split() + common.split() + debug.replace("-O0", optimise).split() + ["-std=gnu11"]


def build(sources, function, optimise, temp):
    for source in sources:
        if (ROOT / "backend") in (ROOT / source).resolve().parents:
            sys.exit("record: %s is under backend/, which holds ST's network" % source)
    flags = toolchain_flags(optimise) + ["-I" + d for d in INCLUDES]
    objects = []
    for source in sources:
        objects.append(str(temp / (pathlib.Path(source).stem + ".o")))
        subprocess.run([GCC, *flags, "-c", source, "-o", objects[-1]], cwd=ROOT, check=True)
    script = temp / "image.ld"
    script.write_text("SECTIONS { .text 0x%x : { *(.text*) *(.rodata*) } .data 0x%x : { *(.data*) *(.bss*) *(COMMON) } }\n" % (CODE, DATA))
    elf, image = temp / "image.elf", temp / "image.bin"
    subprocess.run([GCC, *flags, "--specs=nano.specs", "-nostartfiles", "-Wl,--gc-sections", "-Wl,-e," + function,
                    "-T", str(script), *objects, "-o", str(elf)], cwd=ROOT, check=True)
    subprocess.run(["arm-none-eabi-objcopy", "-O", "binary", "-j", ".text", str(elf), str(image)], check=True)
    symbols = subprocess.run(["arm-none-eabi-nm", str(elf)], capture_output=True, text=True, check=True).stdout
    entry = int(re.search(r"^([0-9a-f]+) T %s$" % re.escape(function), symbols, re.M).group(1), 16)
    return image.read_bytes(), entry, flags


def trace(image, entry, arguments, objects, returned):
    """run the function and return its instructions as tokens, the cycles they take alone, and what it returned."""
    import capstone
    import unicorn
    from unicorn import arm_const as arm

    decoder = capstone.Cs(capstone.CS_ARCH_ARM, capstone.CS_MODE_THUMB | capstone.CS_MODE_MCLASS)
    decoder.detail = True
    machine = unicorn.Uc(unicorn.UC_ARCH_ARM, unicorn.UC_MODE_THUMB | unicorn.UC_MODE_MCLASS)
    machine.ctl_set_cpu_model(arm.UC_CPU_ARM_CORTEX_M33)
    for start, size in ((CODE, CODE_SIZE), (DATA, DATA_SIZE), (STACK, STACK_SIZE), (INPUT, INPUT_SIZE), (CYCCNT & ~0xFFF, 0x1000)):
        machine.mem_map(start, size)
    machine.mem_write(CODE, image)

    decoded, tokens = {}, []
    cycles = 0
    now = None          # (address, size) of the instruction that runs
    accesses = []       # what it did so far, as (is_write, address)
    loaded = frozenset()    # what the last entry loaded, when it was a load

    def decode(address, size):
        instr = next(decoder.disasm(bytes(machine.mem_read(address, size)), address))
        reads, writes = instr.regs_access()
        # an instruction that loads or stores several registers does it one after the other, so only its last register is what the next instruction can wait for.
        listed = [o.reg for o in instr.operands if o.type == capstone.arm.ARM_OP_REG and o.access & capstone.CS_AC_WRITE]
        is_store = instr.mnemonic.startswith(("st", "push", "vst", "vpush"))
        return frozenset(reads), frozenset(listed[-1:] if instr.mnemonic.startswith(("ldm", "pop")) else writes), is_store

    def finish(next_address):
        nonlocal cycles, loaded
        address, size = now
        reads, writes, is_store = decoded[address]
        uses = "+" if loaded & reads else ""
        # a store exclusive reads the word it compares inside the emulator, which the core does not.
        done = [a for is_write, a in accesses if is_write == is_store]
        if accesses and not done:
            sys.exit("record: the instruction at 0x%x accesses memory in a way the recorder does not know" % address)
        loaded = frozenset()
        if not done:
            taken = next_address != address + size
            tokens.append(("b" if taken else "a") + uses)
            cycles += 1 + taken + bool(uses)
            return
        for a in done:
            number = next((str(i) for i, (_, start, length) in enumerate(objects) if start <= a < start + length), "-")
            # a store that reaches no bank is over in its cycle and nothing waits for it.
            tokens.append(("a" if is_store and number == "-" else ("s" if is_store else "l") + number) + uses)
            cycles += 1 + bool(uses)
            uses = ""
        if not is_store:
            loaded = writes

    def on_code(_machine, address, size, _data):
        nonlocal now
        if now is not None:
            finish(address)
        if address not in decoded:
            decoded[address] = decode(address, size)
        now = (address, size)
        accesses.clear()

    def on_access(_machine, access, address, _size, _value, _data):
        is_write = access == unicorn.UC_MEM_WRITE
        if address == CYCCNT and not is_write:
            machine.mem_write(CYCCNT, (cycles + (1 if loaded & decoded[now[0]][0] else 0)).to_bytes(4, "little"))
        accesses.append((is_write, address))

    machine.hook_add(unicorn.UC_HOOK_CODE, on_code)
    machine.hook_add(unicorn.UC_HOOK_MEM_READ | unicorn.UC_HOOK_MEM_WRITE, on_access)
    for register, value in zip((arm.UC_ARM_REG_R0, arm.UC_ARM_REG_R1, arm.UC_ARM_REG_R2, arm.UC_ARM_REG_R3), arguments):
        machine.reg_write(register, value)
    machine.reg_write(arm.UC_ARM_REG_SP, STACK + STACK_SIZE - 0x100)
    machine.reg_write(arm.UC_ARM_REG_LR, RETURN | 1)
    machine.emu_start(entry | 1, RETURN)
    finish(RETURN)
    if returned is None:
        words = [machine.reg_read(arm.UC_ARM_REG_R0)]
    else:
        data = machine.mem_read(returned[0], returned[1] * 4)
        words = [int.from_bytes(data[i:i + 4], "little") for i in range(0, len(data), 4)]
    return tokens, cycles, words


def fold(tokens):
    """store what repeats once. the shortest repeats go first, so an inner loop is one token by the time the loop around it is looked at."""
    period = 1
    while period <= len(tokens) // 2:
        same = bytes(map(operator.eq, tokens, tokens[period:]))
        out, at = [], 0
        for run in re.finditer(rb"\x01+", same):
            start = max(run.start(), at)
            count = (run.end() - start) // period + 1
            if count < 2 or (count - 1) * period < 6:
                continue
            out += tokens[at:start]
            out.append("(%s)*%d" % (" ".join(tokens[start:start + period]), count))
            at = start + count * period
        tokens = out + tokens[at:]
        period += 1
    return tokens


def record(name):
    what = RECORDINGS[name]
    optimise, objects = what.get("optimise", "-O0"), what["objects"]
    with tempfile.TemporaryDirectory() as temp:
        image, entry, flags = build(what["sources"], what["function"], optimise, pathlib.Path(temp))
    tokens, cycles, words = trace(image, entry, what["arguments"], objects, what.get("returned"))
    compiler = subprocess.run([GCC, "--version"], capture_output=True, text=True, check=True).stdout.splitlines()[0]
    lines = ["laxity program 1", "function " + what["function"], "arguments " + " ".join(map(str, what["arguments"]))]
    lines += ["source %s %s" % (hashlib.sha256((ROOT / s).read_bytes()).hexdigest(), s) for s in what["sources"]]
    lines += ["compiler " + compiler, "flags " + " ".join(flags)]
    lines += ["object " + o[0] for o in objects]
    lines += ["returned " + " ".join(map(str, words)), "instructions %d" % len(tokens), "cycles %d" % cycles,
              "code", " ".join(fold(tokens)), "end"]
    text = "\n".join(lines) + "\n"
    if len(text) >= LONGEST_FILE:
        sys.exit("record: %s takes %d bytes, and a program file has to stay under %d" % (name, len(text), LONGEST_FILE))
    return text


def main(argv):
    into = PROGRAMS
    if argv[:1] == ["--into"] and len(argv) > 1:
        into, argv = pathlib.Path(argv[1]), argv[2:]
    unknown = [n for n in argv if n not in RECORDINGS]
    if unknown:
        sys.exit("%s\nrecord: no recording is called %s, there are %s" % (__doc__, " or ".join(unknown), " ".join(RECORDINGS)))
    for name in argv or RECORDINGS:
        text = record(name)
        (into / (name + ".txt")).write_text(text)
        found = dict(line.split(" ", 1) for line in text.splitlines() if line.startswith(("instructions ", "cycles ", "returned ")))
        print("%-20s %7s instructions %7s cycles %6d bytes, returned %s" % (name, found["instructions"], found["cycles"], len(text), found["returned"]))


if __name__ == "__main__":
    main(sys.argv[1:])
