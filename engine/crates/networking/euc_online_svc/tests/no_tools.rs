//! A build without the `tools` feature has no dev sign-in at all.
#![cfg(not(feature = "tools"))]

mod common;

use common::*;
use euc_online_svc::Platforms;
use tonic::Code;

#[test]
fn dev_sign_in_refused_without_tools() {
    let setup = setup(Platforms::new());
    let (code, message) = login_code(&setup, "dev", b"anything".to_vec());
    assert_eq!(code, Code::Unauthenticated);
    assert_eq!(message, "sign-in refused");
    assert!(!Platforms::new().dev_on());
}
