//! Dev: ui_eval <js expression> - evaluate on the game's live menu page over DevTools (read/inspect only).
fn main() {
    let expr = std::env::args().nth(1).expect("expr");
    let page = acecm::gameui::menu_page();
    match acecm::gameui::evaluate(&expr, &page, 15.0, 1, false) {
        Ok(v) => println!("{}", acecm::gameui::js_value(&v)),
        Err(e) => println!("ERR {e}"),
    }
}
