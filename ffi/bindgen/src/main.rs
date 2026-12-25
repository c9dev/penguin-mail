//! UniFFI's Swift generator, run in library mode over the built
//! `mailrs-ffi` by `scripts/build-native-mac.sh`.

fn main() {
    uniffi::uniffi_bindgen_swift();
}
