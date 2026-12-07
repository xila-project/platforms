use super::*;

fn filter(input: &[u8]) -> (std::vec::Vec<u8>, std::vec::Vec<Command>) {
    let mut terminal = std::vec::Vec::new();
    let mut commands = std::vec::Vec::new();
    let mut filter = Filter::new();
    for &byte in input {
        filter.feed(
            byte,
            |byte| terminal.push(byte),
            |command| commands.push(command),
        );
    }
    (terminal, commands)
}

#[test]
fn passes_text_and_overlapping_prefixes_to_the_console() {
    let input = b"IIIMPRx IMPROVE\r";
    let (terminal, commands) = filter(input);
    assert_eq!(terminal, input);
    assert!(commands.is_empty());
}

#[test]
fn keeps_rpc_frames_and_their_terminator_out_of_console_input() {
    let mut input = b"I'm here\r".to_vec();
    input.extend_from_slice(Packet::new(3, &[2, 0]).as_bytes());
    input.extend_from_slice(b"ok\r");
    let (terminal, commands) = filter(&input);
    assert_eq!(terminal, b"I'm here\rok\r");
    assert!(matches!(commands.as_slice(), [Command::State]));
}

#[test]
fn checks_length_and_checksum_before_accepting_credentials() {
    let payload = [1, 5, 2, b'x', b'y', 1, b'Z'];
    let mut frame = Packet::new(3, &payload).as_bytes().to_vec();
    let checksum = frame.len() - 2;
    frame[checksum] ^= 1;
    let (terminal, commands) = filter(&frame);
    assert!(terminal.is_empty());
    assert!(matches!(commands.as_slice(), [Command::Invalid]));

    let frame = Packet::new(3, &[1, 3, 1, b'x', 0]);
    let (terminal, commands) = filter(frame.as_bytes());
    assert!(terminal.is_empty());
    let [Command::Configure(configuration)] = commands.as_slice() else {
        panic!("expected an open-network configuration");
    };
    assert!(configuration.credential.as_bytes().unwrap().is_empty());
}

#[test]
fn discards_an_oversize_frame_then_resumes_console_input() {
    let mut input = b"IMPROV\x01\x03\xff".to_vec();
    input.extend([b'X'; 255]);
    input.extend_from_slice(b"\0\ntext\r");
    let (terminal, commands) = filter(&input);
    assert_eq!(terminal, b"text\r");
    assert!(matches!(commands.as_slice(), [Command::Invalid]));
}

#[test]
fn packet_encoding_matches_the_wire_format() {
    assert_eq!(
        Packet::new(1, &[2]).as_bytes(),
        b"IMPROV\x01\x01\x01\x02\xe2\n"
    );
    let packet = Packet::result(3, &[b"A", b"BC"]).unwrap();
    assert_eq!(&packet.as_bytes()[9..16], &[3, 5, 1, b'A', 2, b'B', b'C']);
    assert!(Packet::result(3, &[&[0; 128]]).is_none());
}

#[test]
fn provisioned_state_result_uses_the_state_request_identifier() {
    assert_eq!(
        &Packet::current_state_result().as_bytes()[7..11],
        &[4, 2, 2, 0]
    );
}

#[test]
fn expired_frame_wipes_data_and_passes_the_next_console_line() {
    let mut filter = Filter::new();
    for &byte in b"IMPROV\x01\x03\x08\x01\x06" {
        filter.feed(
            byte,
            |_| panic!("unexpected terminal byte"),
            |_| panic!("unexpected command"),
        );
    }
    assert!(filter.in_progress());
    filter.expire(|_| panic!("the incomplete frame must stay out of terminal input"));
    assert!(filter.data.iter().all(|&byte| byte == 0));
    let mut terminal = std::vec::Vec::new();
    for &byte in b"echo\r" {
        filter.feed(
            byte,
            |byte| terminal.push(byte),
            |_| panic!("unexpected command"),
        );
    }
    assert_eq!(terminal, b"echo\r");
    assert!(!filter.in_progress());
}
