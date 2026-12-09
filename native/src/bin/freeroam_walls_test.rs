//! Dev: freeroam_walls_test <archive> status|on|off - the wall patch on a TEST archive.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let pkg = std::path::Path::new(&a[1]);
    match a[2].as_str() {
        "verify" => println!("{}", acecm::kspkg_write::verify(pkg)),
        "status" => println!("{:?}", acecm::freeroamwalls::count_in(pkg)),
        "on" | "off" => {
            println!("{:?}", acecm::freeroamwalls::set_in(pkg, a[2] == "on"));
            println!("{:?}", acecm::freeroamwalls::count_in(pkg));
        }
        _ => eprintln!("status|on|off"),
    }
}
