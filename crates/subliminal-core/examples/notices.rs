//! Prints license acknowledgements for the bundled syntax definitions and color schemes.
//! Used to generate THIRD-PARTY-NOTICES.md: `cargo run -p subliminal-core --example notices`.

fn main() {
    println!("{}", two_face::acknowledgement::listing().to_md());
}
