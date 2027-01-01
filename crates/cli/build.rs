use std::path::Path;

// `theme guide` lists the variables of the design-system which the app is built with.
fn main() {
    let tokens = "../../app/node_modules/@3pino/design-system/src/tokens.css";
    println!("cargo::rerun-if-changed={tokens}");
    // The CLI is checked and tested without the app's npm packages too; CI and the release check that the
    // variables are there
    let text = std::fs::read_to_string(tokens).unwrap_or_else(|_| {
        println!("cargo::warning=`theme guide` lists no variables: run `npm ci` in app/ first");
        "https://github.com/3pino/design-system/blob/main/src/tokens.css\n".to_owned()
    });
    let out = std::env::var_os("OUT_DIR").expect("set by cargo");
    std::fs::write(Path::new(&out).join("tokens.css"), text).expect("OUT_DIR is writable");
}
