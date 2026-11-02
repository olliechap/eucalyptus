//! Fuzzes the gRPC-Web reply reader (`euc_online`'s `grpc_web` over `http1`): the first two
//! bytes choose split points, and the outcome must not depend on them; a reply that reads must
//! survive its own encoder. Seeds: `seeds/grpc_web_reply/`.

#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    euc_online::fuzzing::read_reply(bytes);
});
