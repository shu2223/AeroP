use aerop3::{Cipher, OVERHEAD, Receiver, Sender};
#[test]
fn authenticates_before_advancing_window() {
    for suite in [Cipher::Aes, Cipher::ChaCha] {
        let key = [42; 36];
        let mut tx = Sender::new(suite, 1, &key).unwrap();
        let mut rx = Receiver::new(suite, 1, &key).unwrap();
        let mut frame = [0; OVERHEAD + 5];
        frame[16..21].copy_from_slice(b"hello");
        tx.seal(&mut frame).unwrap();
        let saved = frame;
        for i in 0..frame.len() {
            let mut bad = saved;
            bad[i] ^= 1;
            assert!(rx.open(&mut bad).is_err());
        }
        assert_eq!(rx.open(&mut frame).unwrap(), b"hello");
        assert!(rx.open(&mut saved.clone()).is_err());
    }
}
#[test]
fn reordering_across_window_boundary() {
    let mut tx = Sender::new(Cipher::Aes, 2, &[7; 36]).unwrap();
    let mut rx = Receiver::new(Cipher::Aes, 2, &[7; 36]).unwrap();
    let mut frames = Vec::new();
    for _ in 0..4097 {
        let mut b = [0; 33];
        tx.seal(&mut b).unwrap();
        frames.push(b);
    }
    assert!(rx.open(&mut frames[4096]).is_ok());
    assert!(rx.open(&mut frames[0]).is_err());
    assert!(rx.open(&mut frames[1]).is_ok());
    assert!(rx.open(&mut frames[4095]).is_ok());
}
#[test]
fn size_and_session_boundaries() {
    let mut tx = Sender::new(Cipher::ChaCha, 1, &[9; 36]).unwrap();
    for n in [0, 16, 32, 9033] {
        assert!(tx.seal(&mut vec![0; n]).is_err());
    }
    assert_eq!(tx.count(), 0);
    let mut b = vec![0; 9032];
    tx.seal(&mut b).unwrap();
    for (suite, e, k) in [
        (Cipher::ChaCha, 2, 9),
        (Cipher::Aes, 1, 9),
        (Cipher::ChaCha, 1, 8),
    ] {
        let mut rx = Receiver::new(suite, e, &[k; 36]).unwrap();
        assert!(rx.open(&mut b.clone()).is_err());
    }
}
