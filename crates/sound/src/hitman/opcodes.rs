//! The Hit bytecode: opcode table and a linear disassembler.
//! Dispatch reads `byte = *pc++` and `op = byte - 1` (8-bit), then jumps through a 97-entry table, so bytes 1..97 are the opcode slots and 0, 98..255 are illegal.
//! Slots 26 and 52..61 (byte values), along with bytes 0 and 98..255, go to "Illegal Instruction"; bytes 15, 29, 30, 93 and 94 are no-ops.
//! Operand kinds: `R` register byte (>= 75 → "Illegal Register Id", then 1), `B` immediate byte, `L` i32 immediate, `J` i32 offset from the data block start, `E` i32 entry point id, `P` i32 property id.
//! Names are descriptive.

/// Operand kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    R,
    B,
    L,
    J,
    E,
    P,
}

impl Operand {
    pub fn size(self) -> usize {
        match self {
            Operand::R | Operand::B => 1,
            _ => 4,
        }
    }
}

/// One opcode slot.
#[derive(Clone, Copy, Debug)]
pub struct OpInfo {
    /// The byte in the bytecode (`DoCommand`'s case + 1).
    pub byte: u8,
    pub name: &'static str,
    pub operands: &'static [Operand],
    pub semantics: &'static str,
}

use Operand::{B, E, J, L, P, R};
use framework::cast::*;

/// Every legal byte, in byte order (case = byte - 1).
pub const OPCODES: &[OpInfo] = &[
    OpInfo {
        byte: 1,
        name: "note_for",
        operands: &[R, R],
        semantics: "reads reg[a]; note ticks = reg[b]; NoteOn (failure: \"Could not set patch - file or resource not found\")",
    },
    OpInfo { byte: 2, name: "note_on", operands: &[B], semantics: "skips a byte; NoteOn" },
    OpInfo {
        byte: 3,
        name: "note_off",
        operands: &[B],
        semantics: "skips a byte; patch Stop() (its result is DoCommand's)",
    },
    OpInfo { byte: 4, name: "loadb", operands: &[R, B], semantics: "reg[a] = imm8 (kTrackCmdLoadb)" },
    OpInfo { byte: 5, name: "loadl", operands: &[R, L], semantics: "reg[a] = imm32 (kTrackCmdLoadl)" },
    OpInfo { byte: 6, name: "set", operands: &[R, R], semantics: "reg[a] = reg[b] (kTrackCmdSet)" },
    OpInfo { byte: 7, name: "call", operands: &[J], semantics: "push return pc (front); pc = base + J" },
    OpInfo { byte: 8, name: "return", operands: &[], semantics: "pop pc; empty stack: end (as byte 12)" },
    OpInfo { byte: 9, name: "wait", operands: &[R], semantics: "wait = reg[a] ms" },
    OpInfo {
        byte: 10,
        name: "call_entry",
        operands: &[E],
        semantics: "push return pc; pc = HitMan->TrackDataEntryPoint(E) (base unchanged)",
    },
    OpInfo { byte: 11, name: "wait_note", operands: &[], semantics: "patch playing: pc -= 1, wait = 2 (poll)" },
    OpInfo { byte: 12, name: "end", operands: &[], semantics: "running: running = 0, Release" },
    OpInfo { byte: 13, name: "jump", operands: &[J], semantics: "pc = base + J" },
    OpInfo { byte: 14, name: "test", operands: &[R], semantics: "zero = v == 0, greater = v > 0, less = v < 0" },
    OpInfo { byte: 15, name: "nop", operands: &[], semantics: "nothing" },
    OpInfo { byte: 16, name: "add", operands: &[R, R], semantics: "reg[a] += reg[b]" },
    OpInfo { byte: 17, name: "sub", operands: &[R, R], semantics: "reg[a] -= reg[b]" },
    OpInfo { byte: 18, name: "div", operands: &[R, R], semantics: "reg[a] /= reg[b] (signed)" },
    OpInfo { byte: 19, name: "mul", operands: &[R, R], semantics: "reg[a] *= reg[b]" },
    OpInfo { byte: 20, name: "cmp", operands: &[R, R], semantics: "zero = a == b, greater = a > b, less = a < b" },
    OpInfo { byte: 21, name: "lt", operands: &[R, R], semantics: "reg[a] = reg[a] < reg[b]" },
    OpInfo { byte: 22, name: "gt", operands: &[R, R], semantics: "reg[a] = reg[a] > reg[b]" },
    OpInfo { byte: 23, name: "not", operands: &[R], semantics: "reg[a] = reg[a] == 0" },
    OpInfo {
        byte: 24,
        name: "random",
        operands: &[R, R, R],
        semantics: "reg[a] = HitMan->Random(reg[c], reg[b]) (in [reg[b], reg[c]) when reg[c] > reg[b])",
    },
    OpInfo { byte: 25, name: "abs", operands: &[R], semantics: "reg[a] = |reg[a]|" },
    OpInfo { byte: 27, name: "stop", operands: &[], semantics: "Stop()" },
    OpInfo { byte: 28, name: "stop_if_zero", operands: &[R], semantics: "reg[a] == 0: Stop()" },
    OpInfo { byte: 29, name: "nop", operands: &[], semantics: "nothing" },
    OpInfo { byte: 30, name: "nop", operands: &[], semantics: "nothing" },
    OpInfo { byte: 31, name: "load_indirect", operands: &[R, R], semantics: "reg[a] = reg[reg[b]]" },
    OpInfo { byte: 32, name: "loop", operands: &[], semantics: "pc = mark" },
    OpInfo { byte: 33, name: "mark", operands: &[], semantics: "mark = pc" },
    OpInfo { byte: 34, name: "callback", operands: &[R, R], semantics: "HitMan->Callback(reg[a], reg[b]) (returns 0)" },
    OpInfo { byte: 35, name: "list_add", operands: &[R], semantics: "hitlist.Add(reg[a])" },
    OpInfo { byte: 36, name: "list_remove", operands: &[R], semantics: "hitlist.Remove(reg[a])" },
    OpInfo { byte: 37, name: "list_clear", operands: &[], semantics: "hitlist.RemoveAll()" },
    OpInfo { byte: 38, name: "list_criterion", operands: &[R], semantics: "hitlist.SetCriterion(reg[a])" },
    OpInfo { byte: 39, name: "list_choose", operands: &[R], semantics: "reg[a] = hitlist.Choose()" },
    OpInfo { byte: 40, name: "gt", operands: &[R, R], semantics: "reg[a] = reg[a] > reg[b]" },
    OpInfo { byte: 41, name: "nand", operands: &[R, R], semantics: "reg[a] = !(reg[a] && reg[b])" },
    OpInfo { byte: 42, name: "or", operands: &[R, R], semantics: "reg[a] |= reg[b]" },
    OpInfo { byte: 43, name: "nor", operands: &[R, R], semantics: "reg[a] = !(reg[a] || reg[b])" },
    OpInfo { byte: 44, name: "xor", operands: &[R, R], semantics: "reg[a] ^= reg[b]" },
    OpInfo { byte: 45, name: "min", operands: &[R, L], semantics: "reg[a] > L: reg[a] = L" },
    OpInfo { byte: 46, name: "max", operands: &[R, L], semantics: "reg[a] < L: reg[a] = L" },
    OpInfo { byte: 47, name: "inc", operands: &[R], semantics: "reg[a] += 1" },
    OpInfo { byte: 48, name: "dec", operands: &[R], semantics: "reg[a] -= 1" },
    OpInfo { byte: 49, name: "touch", operands: &[R], semantics: "reads reg[a]" },
    OpInfo {
        byte: 50,
        name: "play_track",
        operands: &[R],
        semantics: "StartSndDependent(reg[a]) (0: \"Attempt to playtrack 0\")",
    },
    OpInfo {
        byte: 51,
        name: "kill_track",
        operands: &[R],
        semantics: "reg[a] == 0: Kill(); else kill the track whose definition is reg[a]",
    },
    OpInfo { byte: 62, name: "beq", operands: &[J], semantics: "zero: pc = base + J" },
    OpInfo { byte: 63, name: "bne", operands: &[J], semantics: "!zero: pc = base + J" },
    OpInfo { byte: 64, name: "bgt", operands: &[J], semantics: "greater && !zero: jump" },
    OpInfo { byte: 65, name: "blt", operands: &[J], semantics: "less && !zero: jump" },
    OpInfo { byte: 66, name: "bge", operands: &[J], semantics: "greater || zero: jump" },
    OpInfo { byte: 67, name: "ble", operands: &[J], semantics: "less || zero: jump" },
    OpInfo {
        byte: 68,
        name: "set_list",
        operands: &[R],
        semantics: "hitlist = reg[a] ? HitMan->GetHitList(reg[a]) : definition's (\"Undefined Hit List\")",
    },
    OpInfo {
        byte: 69,
        name: "seq_fade",
        operands: &[R],
        semantics: "another playing member of group reg[a]: if its FADE_VOLUME is 0 kill it and stop here (the group is not taken); else set its FADE_RATE = 50000, FADE_REGISTER = FADE_VOLUME, FADE_ACTIVE = 1 (FADE_TARGET untouched, so it fades toward its own target) and retry every 2 ms; no other member: become the group's sound",
    },
    OpInfo {
        byte: 70,
        name: "seq_kill",
        operands: &[R],
        semantics: "another playing member: Kill() self; another stopped member: nothing; else become the group's sound (kTrackCmdSeqGroupKill)",
    },
    OpInfo { byte: 71, name: "seq_kill", operands: &[R], semantics: "same as byte 70" },
    OpInfo {
        byte: 72,
        name: "app_data",
        operands: &[R, R, R],
        semantics: "reg[a] = HitMan->GetSourceDataField(game object, reg[c]) (b checked, unused)",
    },
    OpInfo {
        byte: 73,
        name: "seq_id",
        operands: &[R, R],
        semantics: "reg[b] = GetID() of group reg[a]'s sound (0 without)",
    },
    OpInfo { byte: 74, name: "set", operands: &[R, R], semantics: "reg[a] = reg[b] (kTrackCmdSet)" },
    OpInfo {
        byte: 75,
        name: "set_local_target",
        operands: &[R, R],
        semantics: "target.reg[a] = reg[b] (no target: nothing; kTrackCmdSetLocalTarget)",
    },
    OpInfo {
        byte: 76,
        name: "set_target_local",
        operands: &[R, R],
        semantics: "reg[a] = reg[b] (a local set; kTrackCmdSetTargetLocal)",
    },
    OpInfo { byte: 77, name: "wait_eq", operands: &[R, R], semantics: "until a == b: pc -= 3, wait 2" },
    OpInfo { byte: 78, name: "wait_ne", operands: &[R, R], semantics: "until a != b: pc -= 3, wait 2" },
    OpInfo { byte: 79, name: "wait_gt", operands: &[R, R], semantics: "until a > b: pc -= 3, wait 2" },
    OpInfo { byte: 80, name: "wait_lt", operands: &[R, R], semantics: "until a < b: pc -= 3, wait 2" },
    OpInfo { byte: 81, name: "wait_ge", operands: &[R, R], semantics: "until a >= b: pc -= 3, wait 2" },
    OpInfo { byte: 82, name: "wait_le", operands: &[R, R], semantics: "until a <= b: pc -= 3, wait 2" },
    OpInfo { byte: 83, name: "duck", operands: &[], semantics: "HitMan->DuckMapSetSndobPri(this, reg(-5333541))" },
    OpInfo { byte: 84, name: "unduck", operands: &[], semantics: "HitMan->DuckMapSetSndobPri(this, 0)" },
    OpInfo {
        byte: 85,
        name: "range",
        operands: &[R, R, R],
        semantics: "less = a > b, greater = a < c, zero = a > c || a < b",
    },
    OpInfo {
        byte: 86,
        name: "set_local_global",
        operands: &[R, R],
        semantics: "global property reg[a] = reg[b] (\"Could not set global property at kTrackCmdSetLocalGlobal\" when the cache set fails)",
    },
    OpInfo { byte: 87, name: "set_global_local", operands: &[R, P], semantics: "reg[a] = global property P" },
    OpInfo { byte: 88, name: "throw", operands: &[R, R], semantics: "\"Track threw an exception\", then as byte 91" },
    OpInfo {
        byte: 89,
        name: "set_instance_prop",
        operands: &[R, R, R],
        semantics: "property cache instance (game object) prop reg[c] = reg[a] (b checked; c not read when the game object is 0; \"Could not set global property\" when the set fails)",
    },
    OpInfo { byte: 90, name: "stop_track", operands: &[R], semantics: "stop the track whose definition is reg[a]" },
    OpInfo { byte: 91, name: "set_patch_reg", operands: &[R, R], semantics: "patch.reg[a] = reg[b]" },
    OpInfo { byte: 92, name: "play_patch", operands: &[], semantics: "patch.Play(play args 1..4)" },
    OpInfo { byte: 93, name: "nop", operands: &[], semantics: "nothing" },
    OpInfo { byte: 94, name: "nop", operands: &[], semantics: "nothing" },
    OpInfo { byte: 95, name: "list_index", operands: &[R, R], semantics: "reg[a] = hitlist[min(reg[b], n-1)]" },
    OpInfo { byte: 96, name: "set_direct", operands: &[P, P], semantics: "reg[P1] = reg[P2] (kTrackCmdSetDirect)" },
    OpInfo {
        byte: 97,
        name: "set_indirect",
        operands: &[P, P],
        semantics: "reg[P1] = reg[reg[P2]] (kTrackCmdSetIndirect)",
    },
];

/// The opcode of a byte, `None` for the illegal ones.
pub fn opcode(byte: u8) -> Option<&'static OpInfo> {
    OPCODES.iter().find(|o| o.byte == byte)
}

/// Size of an instruction (opcode byte included); illegal: 1.
pub fn instruction_size(byte: u8) -> usize {
    opcode(byte).map_or(1, |o| 1 + o.operands.iter().map(|x| x.size()).sum::<usize>())
}

/// One decoded instruction.
#[derive(Clone, Debug)]
pub struct Instruction {
    pub offset: usize,
    pub byte: u8,
    pub info: Option<&'static OpInfo>,
    pub operands: Vec<i64>,
}

impl Instruction {
    pub fn size(&self) -> usize {
        instruction_size(self.byte)
    }
    /// Text form: `offset: name a, b`.
    pub fn text(&self) -> String {
        let name = self.info.map_or("ILLEGAL", |i| i.name);
        let mut s = format!("{:04x}: {:<18}", self.offset, name);
        if let Some(info) = self.info {
            let ops: Vec<String> = info
                .operands
                .iter()
                .zip(&self.operands)
                .map(|(k, v)| match k {
                    R => format!("r{v}"),
                    B | L => format!("#{v}"),
                    J => format!("@{:04x}", (*v).trunc::<u32>()),
                    E => format!("entry 0x{:08x}", (*v).trunc::<u32>()),
                    P => format!("p{}", (*v).trunc::<i32>()),
                })
                .collect();
            s.push_str(&ops.join(", "));
        }
        s
    }
}

/// Decodes the instruction at `pos`.
pub fn decode(code: &[u8], pos: usize) -> Instruction {
    let byte = code.get(pos).copied().unwrap_or(0);
    let info = opcode(byte);
    let mut operands = Vec::new();
    if let Some(i) = info {
        let mut p = pos + 1;
        for k in i.operands {
            let v = if k.size() == 1 {
                i64::from(code.get(p).copied().unwrap_or(0))
            } else {
                let mut b = [0u8; 4];
                for (j, x) in b.iter_mut().enumerate() {
                    *x = code.get(p + j).copied().unwrap_or(0);
                }
                i64::from(i32::from_le_bytes(b))
            };
            operands.push(v);
            p += k.size();
        }
    }
    Instruction { offset: pos, byte, info, operands }
}

/// Linear sweep of `code[start..end]`.
pub fn disassemble(code: &[u8], start: usize, end: usize) -> Vec<Instruction> {
    let mut out = Vec::new();
    let mut p = start;
    while p < end {
        let i = decode(code, p);
        p += i.size();
        out.push(i);
    }
    out
}
