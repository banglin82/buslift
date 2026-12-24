//! Bitfield decoding of command, status, and data words.
//!
//! These functions operate on the 16 information bits (bit-times 4..=19,
//! MSB first) as delivered by hardware. Command and status words share the
//! same sync (§4.3.3.5.1.1, §4.3.3.5.3.1), so the caller must decide which
//! interpretation applies from protocol context; the decoders therefore take
//! the raw `u16` value (or a `RawWord`) without guessing.

use milstd1553_core::{
    CommandWord, CoreError, DataWord, RemoteTerminalAddress, StatusWord, Subaddress,
    TransmitReceive,
};

/// Decode a command word from its 16 information bits (§4.3.3.5.1).
///
/// Field layout: `[RT addr:5][T/R:1][subaddr/mode:5][count/mode:5]`.
pub fn decode_command(value: u16) -> Result<CommandWord, CoreError> {
    let rt = RemoteTerminalAddress::new(((value >> 11) & 0x1F) as u8)?;
    let tr = TransmitReceive::from_bit((value >> 10) & 1 == 1);
    let subaddress = Subaddress::new(((value >> 5) & 0x1F) as u8)?;
    let count_or_mode = (value & 0x1F) as u8;
    CommandWord::new(rt, tr, subaddress, count_or_mode)
}

/// Encode a command word to its 16 information bits (§4.3.3.5.1).
#[must_use]
pub fn encode_command(cmd: &CommandWord) -> u16 {
    (u16::from(cmd.rt_address.value()) << 11)
        | (u16::from(cmd.tr.as_bit()) << 10)
        | (u16::from(cmd.subaddress.value()) << 5)
        | u16::from(cmd.count_or_mode_field())
}

/// Decode a status word from its 16 information bits (§4.3.3.5.3).
///
/// Field layout: `[RT addr:5][msg err][instr][svc req][reserved:3]`
/// `[bcast recv][busy][subsys flag][dbc accept][term flag]`.
pub fn decode_status(value: u16) -> Result<StatusWord, CoreError> {
    let rt_address = RemoteTerminalAddress::new(((value >> 11) & 0x1F) as u8)?;
    Ok(StatusWord {
        rt_address,
        message_error: (value >> 10) & 1 == 1,
        instrumentation: (value >> 9) & 1 == 1,
        service_request: (value >> 8) & 1 == 1,
        reserved: ((value >> 5) & 0x7) as u8,
        broadcast_command_received: (value >> 4) & 1 == 1,
        busy: (value >> 3) & 1 == 1,
        subsystem_flag: (value >> 2) & 1 == 1,
        dynamic_bus_control_acceptance: (value >> 1) & 1 == 1,
        terminal_flag: value & 1 == 1,
    })
}

/// Encode a status word to its 16 information bits (§4.3.3.5.3).
#[must_use]
pub fn encode_status(status: &StatusWord) -> u16 {
    (u16::from(status.rt_address.value()) << 11)
        | (u16::from(status.message_error) << 10)
        | (u16::from(status.instrumentation) << 9)
        | (u16::from(status.service_request) << 8)
        | (u16::from(status.reserved & 0x7) << 5)
        | (u16::from(status.broadcast_command_received) << 4)
        | (u16::from(status.busy) << 3)
        | (u16::from(status.subsystem_flag) << 2)
        | (u16::from(status.dynamic_bus_control_acceptance) << 1)
        | u16::from(status.terminal_flag)
}

/// Decode a data word from its 16 information bits (§4.3.3.5.2).
#[must_use]
pub const fn decode_data(value: u16) -> DataWord {
    DataWord::new(value)
}

/// Encode a data word to its 16 information bits (§4.3.3.5.2).
#[must_use]
pub const fn encode_data(data: DataWord) -> u16 {
    data.value()
}
