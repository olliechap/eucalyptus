//! Stands in for getrandom's `fill`.

pub fn fill(dest: &mut [u8]) -> Result<(), ()> {
    dest.fill(7);
    Ok(())
}
