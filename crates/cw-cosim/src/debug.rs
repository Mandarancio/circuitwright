//! What a debugger asks of a chip, whatever runs its program.

/// Whose registers they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    /// R0 to R12, SP, LR, PC and xPSR, then MSP and PSP, each of 4 bytes; with
    /// a floating-point unit also D0 to D15, of 8, and FPSCR.
    CortexM { floats: bool },
    /// R0 to R31 and SREG, of a byte each, SP of 2 and PC of 4.
    Avr,
    /// X0 to X31 and PC, of 4 bytes each.
    RiscV,
    /// PC and then what the chip has, which its own GDB knows.
    Xtensa,
}

impl Arch {
    /// How long each register is, in the order in which GDB counts them.
    pub fn registers(self) -> Vec<usize> {
        match self {
            Arch::CortexM { floats: false } => vec![4; 19],
            Arch::CortexM { floats: true } => [vec![4; 19], vec![8; 16], vec![4]].concat(),
            Arch::Avr => [vec![1; 33], vec![2, 4]].concat(),
            Arch::RiscV => vec![4; 33],
            Arch::Xtensa => Vec::new(),
        }
    }

    /// Where the program counter is among them.
    pub fn counter(self) -> usize {
        match self {
            Arch::CortexM { .. } => 15,
            Arch::Avr => 34,
            Arch::RiscV => 32,
            Arch::Xtensa => 0,
        }
    }
}

/// Where the cores of a chip are to stop.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stops {
    /// Before the instructions at these addresses.
    pub at: Vec<u32>,
    /// After one instruction of this core.
    pub step: Option<usize>,
    /// Whether the others stand still meanwhile.
    pub alone: bool,
}

/// A chip that a debugger can look into. Nothing of this takes time.
pub trait Inspect {
    fn arch(&self) -> Arch;

    fn cores(&self) -> usize {
        1
    }

    /// Whether it can be looked into where it is. If not, it has to go on a
    /// little first.
    fn is_ready(&mut self) -> bool {
        true
    }

    /// One register by its number, where their lengths are not known here.
    fn register(&mut self, _core: usize, _number: usize) -> Result<Vec<u8>, String> {
        Err("there is no such register".into())
    }

    fn set_register(&mut self, _core: usize, _number: usize, _value: &[u8]) -> Result<(), String> {
        Err("there is no such register".into())
    }

    /// The registers of a core, one after the other.
    fn registers(&mut self, core: usize) -> Result<Vec<u8>, String>;

    fn set_registers(&mut self, core: usize, all: &[u8]) -> Result<(), String>;

    /// The memory from `at`; less than `length` where there is no more.
    fn read(&mut self, at: u32, length: usize) -> Result<Vec<u8>, String>;

    fn write(&mut self, at: u32, bytes: &[u8]) -> Result<(), String>;

    /// Lets a chip that has stopped go on, until one of these.
    fn stops(&mut self, stops: &Stops) -> Result<(), String>;

    /// The core that has come to one of them.
    fn hit(&self) -> Option<usize>;
}
