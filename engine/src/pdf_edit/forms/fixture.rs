// A hand-authored AcroForm for both native round trips and desktop input.
// There are no embedded documents, fonts, or actions.
pub fn bytes() -> Vec<u8> {
    use std::fmt::Write;
    fn stream(attrs: &str, ops: &str) -> String {
        format!(
            "<< {attrs} /Length {} >>\nstream\n{ops}\nendstream",
            ops.len()
        )
    }
    let off = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 20 20]",
        "0 0 0 RG 1 1 18 18 re S",
    );
    let on = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 20 20]",
        "0 0 0 RG 1 1 18 18 re S 2 w 3 10 m 8 5 l 17 17 l S",
    );
    let page = stream("", "BT /Helv 11 Tf 48 462 Td (Application) Tj ET");
    let complex = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 200 30] /Resources << /XObject << /Icon 15 0 R >> >>",
        "q /Icon Do Q",
    );
    let items = [
        "<< /Type /Catalog /Pages 2 0 R /AcroForm 5 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Resources << /Font << /Helv 17 0 R >> >> /Contents 14 0 R /Annots [6 0 R 7 0 R 9 0 R 10 0 R 11 0 R 12 0 R 18 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Contents [] /Resources <<>> /Annots [13 0 R] >>",
        "<< /Fields [6 0 R 7 0 R 8 0 R 11 0 R 12 0 R 13 0 R 18 0 R] /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 17 0 R >> >> >>",
        "<< /Type /Annot /Subtype /Widget /P 3 0 R /F 4 /FT /Tx /T (Name) /V (Original) /MaxLen 40 /Rect [48 400 320 432] /MK << /BC [0] /BG [1] >> >>",
        "<< /Type /Annot /Subtype /Widget /P 3 0 R /F 4 /FT /Btn /T (Accept) /V /Off /AS /Off /AP << /N << /Off 15 0 R /Confirmed 16 0 R >> >> /Rect [48 350 68 370] >>",
        "<< /FT /Btn /Ff 32768 /T (Team) /Kids [9 0 R 10 0 R] /V /A >>",
        "<< /Type /Annot /Subtype /Widget /Parent 8 0 R /P 3 0 R /F 4 /AS /A /AP << /N << /Off 15 0 R /A 16 0 R >> >> /Rect [48 300 68 320] >>",
        "<< /Type /Annot /Subtype /Widget /Parent 8 0 R /P 3 0 R /F 4 /AS /Off /AP << /N << /Off 15 0 R /B 16 0 R >> >> /Rect [110 300 130 320] >>",
        "<< /Type /Annot /Subtype /Widget /P 3 0 R /F 4 /FT /Ch /Ff 131072 /T (City) /Opt [[(BJ) (Beijing)] [(SH) (Shanghai)]] /V (BJ) /I [0] /Rect [48 245 300 275] >>",
        "<< /Type /Annot /Subtype /Widget /P 3 0 R /F 4 /FT /Tx /Ff 1 /T (Code) /V (Read only) /Rect [48 180 300 210] >>",
        "<< /Type /Annot /Subtype /Widget /P 4 0 R /F 4 /FT /Tx /Ff 4096 /T (Notes) /V () /Rect [48 300 320 430] >>",
        &page,
        &off,
        &on,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
        "<< /Type /Annot /Subtype /Widget /P 3 0 R /F 4 /FT /Tx /T (Artwork) /V (Protected) /Rect [48 102 248 132] /AP << /N 19 0 R >> >>",
        &complex,
    ];
    let mut file = String::from("%PDF-1.6\n");
    let mut refs = String::from("0000000000 65535 f \n");
    for (i, item) in items.iter().enumerate() {
        writeln!(refs, "{:010} 00000 n ", file.len()).unwrap();
        writeln!(file, "{} 0 obj\n{item}\nendobj", i + 1).unwrap();
    }
    let offset = file.len();
    let count = items.len() + 1;
    writeln!(file,"xref\n0 {count}\n{refs}trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF").unwrap();
    file.into_bytes()
}
