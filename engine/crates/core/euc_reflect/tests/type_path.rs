//! ECS-22: every derived type has one path, from the same tokens as its `TypePath::PATH`.

use euc_reflect::__derive::TypePath;
use euc_reflect::Reflect;

#[derive(Reflect)]
struct AtRoot;

mod outer {
    pub mod inner {
        #[derive(euc_reflect::Reflect)]
        pub struct Nested(pub u8);
    }

    #[derive(euc_reflect::Reflect)]
    #[reflect(path = "my_game::Pinned")]
    pub struct Pinned;

    #[allow(non_camel_case_types)]
    #[derive(euc_reflect::Reflect)]
    pub struct r#loop;
}

#[allow(non_snake_case)]
mod r#match {
    #[derive(euc_reflect::Reflect)]
    pub struct InRaw;
}

fn declared_in_a_function() -> (&'static str, &'static str) {
    #[derive(Reflect)]
    struct Local;
    (Local::type_info().path, <Local as TypePath>::PATH)
}

fn both<T: Reflect + TypePath>() -> (&'static str, &'static str) {
    (T::type_info().path, T::PATH)
}

#[test]
fn derive_emits_path() {
    for ((info, constant), expected) in [
        (both::<AtRoot>(), "type_path::AtRoot"),
        (
            both::<outer::inner::Nested>(),
            "type_path::outer::inner::Nested",
        ),
        (both::<outer::Pinned>(), "my_game::Pinned"),
        (both::<outer::r#loop>(), "type_path::outer::loop"),
        (both::<r#match::InRaw>(), "type_path::r#match::InRaw"),
        (declared_in_a_function(), "type_path::Local"),
    ] {
        assert_eq!(info, expected);
        assert_eq!(constant, expected);
    }
    // The display name keeps the source text, and the short name is the path's last segment.
    let info = outer::r#loop::type_info();
    assert_eq!(info.name, "r#loop");
    assert_eq!(info.short_name(), "loop");
    assert_eq!(outer::Pinned::type_info().name, "Pinned");
    // A hand-written leaf's path is its name.
    assert_eq!(u32::type_info().path, "u32");
}
