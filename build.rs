fn main() {
    // The migrations are read at compile time, so a new or renamed one must rebuild the crate.
    println!("cargo::rerun-if-changed=database/migrations");
}
