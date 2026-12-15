//! 协议协商、帧长度和方向验证。

use super::*;

#[test]
fn negotiation_requires_the_requested_capabilities_and_overlapping_versions() {
    let wanted = Offer::new(2, 5, 0b0101).unwrap();
    assert_eq!(wanted.negotiate(Offer::new(1, 4, 0b0111).unwrap()), Some(4));
    assert_eq!(wanted.negotiate(Offer::new(5, 6, 0b0111).unwrap()), Some(5));
    assert_eq!(wanted.negotiate(Offer::new(6, 7, 0b0111).unwrap()), None);
    assert_eq!(wanted.negotiate(Offer::new(1, 4, 0b1011).unwrap()), None);
    assert_eq!(Offer::new(0, 1, 1), None);
    assert_eq!(Offer::new(3, 2, 1), None);
}

#[test]
fn frames_round_trip_and_fail_closed() {
    let offer = Offer::new(1, 4, 7).unwrap();
    let messages = [
        Message::Hello(offer),
        Message::Ready(Offer::new(2, 2, 1).unwrap()),
        Message::Request(1, b"hello".to_vec()),
        Message::Done(1, Vec::new()),
        Message::Cancel(7),
        Message::Chunk(7, vec![7]),
        Message::Error(7, vec![0xff]),
    ];
    let mut stream = Vec::new();
    for msg in &messages {
        msg.write(&mut stream).unwrap();
    }
    let mut reader = stream.as_slice();
    for msg in &messages {
        assert_eq!(&Message::read(&mut reader).unwrap(), msg);
    }
    assert!(reader.is_empty());
    assert!(Message::Ready(offer).write(Vec::new()).is_err());
    assert!(Message::Cancel(0).write(Vec::new()).is_err());
    assert!(Message::Chunk(7, vec![]).write(Vec::new()).is_err());
    for len in [0u32, 8, u32::MAX] {
        assert_eq!(
            Message::read(&len.to_le_bytes()[..]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
    assert_eq!(
        Message::read(&stream[..8]).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
    stream[4] = 99;
    assert_eq!(
        Message::read(&stream[..]).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    stream[4] = 1;
    stream[4 + HEADER] ^= 1;
    assert_eq!(
        Message::read(&stream[..]).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}
