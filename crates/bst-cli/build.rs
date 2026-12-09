//! Single-file exe: link the Visual C++ runtime statically (no VCRUNTIME140.dll / VC++ Redistributable needed).
//! The Universal CRT stays dynamic; it is part of Windows 10 and later.
fn main() {
    static_vcruntime::metabuild();
}
