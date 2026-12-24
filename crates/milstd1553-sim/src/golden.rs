//! Standards-derived golden vectors for MIL-STD-1553C.
//!
//! Unlike the public-dataset importers in [`crate::import`], these vectors are
//! hand-derived **directly from the standard** and carry the expected 16-bit
//! information-field encoding (and, for words, the odd-parity bit). They are
//! the workspace's ground truth for low-level word/parity encoding and wire
//! order (§4.3.3.5–§4.3.3.6), independent of any dataset's provenance.
//!
//! Each vector cites the paragraph it derives from. The companion tests assert
//! that [`milstd1553_codec`] reproduces every `info`/`parity`/`wire` value and
//! round-trips it back to the typed value, so an arithmetic error in either
//! the codec or these constants is caught.

use milstd1553_core::{
    CommandWord, DataWord, Message, MessageType, RemoteTerminalAddress, StatusWord, Subaddress,
    TransmitReceive,
};

fn rt(addr: u8) -> RemoteTerminalAddress {
    RemoteTerminalAddress::new(addr).expect("golden RT address in range")
}

fn sa(addr: u8) -> Subaddress {
    Subaddress::new(addr).expect("golden subaddress in range")
}

fn cmd(rt_addr: u8, tr: TransmitReceive, subaddr: u8, count_or_mode: u8) -> CommandWord {
    CommandWord::new(rt(rt_addr), tr, sa(subaddr), count_or_mode).expect("golden command word")
}

/// A golden command-word vector (§4.3.3.5.1).
#[derive(Debug, Clone)]
pub struct CommandVector {
    /// Short identifier.
    pub name: &'static str,
    /// Standard paragraph this vector derives from.
    pub paragraph: &'static str,
    /// The typed command word.
    pub word: CommandWord,
    /// Expected 16-bit information field.
    pub info: u16,
}

/// A golden status-word vector (§4.3.3.5.3).
#[derive(Debug, Clone)]
pub struct StatusVector {
    /// Short identifier.
    pub name: &'static str,
    /// Standard paragraph this vector derives from.
    pub paragraph: &'static str,
    /// The typed status word.
    pub word: StatusWord,
    /// Expected 16-bit information field.
    pub info: u16,
}

/// A golden data-word vector (§4.3.3.5.2).
#[derive(Debug, Clone)]
pub struct DataVector {
    /// Short identifier.
    pub name: &'static str,
    /// Standard paragraph this vector derives from.
    pub paragraph: &'static str,
    /// The typed data word.
    pub word: DataWord,
    /// Expected 16-bit information field.
    pub info: u16,
}

/// A golden odd-parity vector (§4.3.3.5.1.6).
#[derive(Debug, Clone, Copy)]
pub struct ParityVector {
    /// Short identifier.
    pub name: &'static str,
    /// Standard paragraph this vector derives from.
    pub paragraph: &'static str,
    /// The 16-bit information field.
    pub info: u16,
    /// Expected odd-parity bit (total number of 1s, including parity, is odd).
    pub parity: bool,
}

/// A golden message-level vector with its expected on-the-wire information
/// words, in transmission order (§4.3.3.6).
#[derive(Debug, Clone)]
pub struct MessageVector {
    /// Short identifier.
    pub name: &'static str,
    /// Standard paragraph this vector derives from.
    pub paragraph: &'static str,
    /// The reconstructed message.
    pub message: Message,
    /// Expected information words in transmission order (parity excluded).
    pub wire: Vec<u16>,
}

/// Golden command words covering receive, transmit, and mode forms
/// (§4.3.3.5.1).
#[must_use]
pub fn command_words() -> Vec<CommandVector> {
    vec![
        CommandVector {
            name: "bc_to_rt_receive",
            paragraph: "§4.3.3.5.1",
            word: cmd(3, TransmitReceive::Receive, 12, 4),
            info: 0x1984,
        },
        CommandVector {
            name: "rt_to_bc_transmit",
            paragraph: "§4.3.3.5.1",
            word: cmd(5, TransmitReceive::Transmit, 1, 2),
            info: 0x2C22,
        },
        CommandVector {
            name: "mode_command_no_data",
            paragraph: "§4.3.3.5.1.7",
            word: cmd(10, TransmitReceive::Transmit, 0, 2),
            info: 0x5402,
        },
    ]
}

/// Golden status words: nominal and message-error (§4.3.3.5.3).
#[must_use]
pub fn status_words() -> Vec<StatusVector> {
    let mut err = StatusWord::nominal(rt(3));
    err.message_error = true;
    vec![
        StatusVector {
            name: "nominal_rt3",
            paragraph: "§4.3.3.5.3",
            word: StatusWord::nominal(rt(3)),
            info: 0x1800,
        },
        StatusVector {
            name: "message_error_rt3",
            paragraph: "§4.3.3.5.3.3",
            word: err,
            info: 0x1C00,
        },
    ]
}

/// Golden data words (§4.3.3.5.2): the field is a transparent 16-bit value.
#[must_use]
pub fn data_words() -> Vec<DataVector> {
    vec![
        DataVector {
            name: "data_1234",
            paragraph: "§4.3.3.5.2",
            word: DataWord::new(0x1234),
            info: 0x1234,
        },
        DataVector {
            name: "data_beef",
            paragraph: "§4.3.3.5.2",
            word: DataWord::new(0xBEEF),
            info: 0xBEEF,
        },
    ]
}

/// Golden odd-parity cases (§4.3.3.5.1.6).
#[must_use]
pub fn parity_cases() -> Vec<ParityVector> {
    vec![
        ParityVector {
            name: "all_zeros",
            paragraph: "§4.3.3.5.1.6",
            info: 0x0000,
            parity: true,
        },
        ParityVector {
            name: "single_one",
            paragraph: "§4.3.3.5.1.6",
            info: 0x0001,
            parity: false,
        },
        ParityVector {
            name: "all_ones",
            paragraph: "§4.3.3.5.1.6",
            info: 0xFFFF,
            parity: true,
        },
        ParityVector {
            name: "mixed_1234",
            paragraph: "§4.3.3.5.1.6",
            info: 0x1234,
            parity: false,
        },
    ]
}

/// Golden BC-to-RT transfer (§4.3.3.6.1): command, data…, status.
#[must_use]
pub fn bc_to_rt() -> MessageVector {
    let command = cmd(3, TransmitReceive::Receive, 12, 4);
    let message = Message::new(MessageType::BcToRt, command)
        .with_status(StatusWord::nominal(rt(3)))
        .with_data(vec![
            DataWord::new(0x1111),
            DataWord::new(0x2222),
            DataWord::new(0x3333),
            DataWord::new(0x4444),
        ]);
    MessageVector {
        name: "bc_to_rt",
        paragraph: "§4.3.3.6.1",
        message,
        wire: vec![0x1984, 0x1111, 0x2222, 0x3333, 0x4444, 0x1800],
    }
}

/// Golden RT-to-BC transfer (§4.3.3.6.2): command, status, data….
#[must_use]
pub fn rt_to_bc() -> MessageVector {
    let command = cmd(5, TransmitReceive::Transmit, 1, 2);
    let message = Message::new(MessageType::RtToBc, command)
        .with_status(StatusWord::nominal(rt(5)))
        .with_data(vec![DataWord::new(0xAAAA), DataWord::new(0x5555)]);
    MessageVector {
        name: "rt_to_bc",
        paragraph: "§4.3.3.6.2",
        message,
        wire: vec![0x2C22, 0x2800, 0xAAAA, 0x5555],
    }
}

/// Golden RT-to-RT transfer (§4.3.3.6.3): recv-cmd, xmit-cmd, xmit-status,
/// data…, recv-status.
#[must_use]
pub fn rt_to_rt() -> MessageVector {
    let recv = cmd(7, TransmitReceive::Receive, 2, 1);
    let xmit = cmd(9, TransmitReceive::Transmit, 3, 1);
    let mut message =
        Message::new(MessageType::RtToRt, recv).with_data(vec![DataWord::new(0xDEAD)]);
    message.command2 = Some(xmit);
    message.status = Some(StatusWord::nominal(rt(9)));
    message.status2 = Some(StatusWord::nominal(rt(7)));
    MessageVector {
        name: "rt_to_rt",
        paragraph: "§4.3.3.6.3",
        message,
        wire: vec![0x3841, 0x4C61, 0x4800, 0xDEAD, 0x3800],
    }
}

/// Golden mode commands: without data (§4.3.3.6.4) and with a transmit data
/// word (§4.3.3.6.5).
#[must_use]
pub fn mode_commands() -> Vec<MessageVector> {
    let without = {
        let command = cmd(10, TransmitReceive::Transmit, 0, 2);
        let message = Message::new(MessageType::ModeWithoutData, command)
            .with_status(StatusWord::nominal(rt(10)));
        MessageVector {
            name: "mode_without_data",
            paragraph: "§4.3.3.6.4",
            message,
            wire: vec![0x5402, 0x5000],
        }
    };
    let with_transmit = {
        let command = cmd(4, TransmitReceive::Transmit, 0, 16);
        let message = Message::new(MessageType::ModeWithDataTransmit, command)
            .with_status(StatusWord::nominal(rt(4)))
            .with_data(vec![DataWord::new(0x00FF)]);
        MessageVector {
            name: "mode_with_data_transmit",
            paragraph: "§4.3.3.6.5",
            message,
            wire: vec![0x2410, 0x2000, 0x00FF],
        }
    };
    vec![without, with_transmit]
}

/// Golden broadcast commands: broadcast BC-to-RT (§4.3.3.6.7.1) and broadcast
/// mode without data (§4.3.3.6.7.3). Broadcast transfers suppress status
/// (§4.3.3.6.7).
#[must_use]
pub fn broadcast_commands() -> Vec<MessageVector> {
    let bc_to_rts = {
        let command = cmd(31, TransmitReceive::Receive, 5, 2);
        let message = Message::new(MessageType::BroadcastBcToRt, command)
            .with_data(vec![DataWord::new(0x0102), DataWord::new(0x0304)]);
        MessageVector {
            name: "broadcast_bc_to_rt",
            paragraph: "§4.3.3.6.7.1",
            message,
            wire: vec![0xF8A2, 0x0102, 0x0304],
        }
    };
    let mode = {
        let command = cmd(31, TransmitReceive::Transmit, 0, 1);
        let message = Message::new(MessageType::BroadcastModeWithoutData, command);
        MessageVector {
            name: "broadcast_mode_without_data",
            paragraph: "§4.3.3.6.7.3",
            message,
            wire: vec![0xFC01],
        }
    };
    vec![bc_to_rts, mode]
}
