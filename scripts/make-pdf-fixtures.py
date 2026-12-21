#!/usr/bin/env python3
"""Write the fictional PDF statements in crates/adzuki-import/tests/pdf (stdlib only, so the fixtures can be remade
anywhere): text placed at fixed points in Helvetica, as a bank's statement lays out its columns.

    python3 scripts/make-pdf-fixtures.py
"""

from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "crates/adzuki-import/tests/pdf"


def pdf(pages: list[list[tuple[float, float, str]]]) -> bytes:
    """A PDF of pages, each a list of (x, y, text) in points from the bottom left, Helvetica 9pt, WinAnsi."""
    objects: list[bytes] = []

    def add(body: bytes) -> int:
        objects.append(body)
        return len(objects)

    font = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>")
    pages_id = len(objects) + 1 + 2 * len(pages)
    kids = []
    for lines in pages:
        ops = ["BT /F1 9 Tf"]
        for x, y, t in lines:
            t = t.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
            ops.append(f"1 0 0 1 {x} {y} Tm ({t}) Tj")
        ops.append("ET")
        stream = "\n".join(ops).encode("cp1252")
        content = add(b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"\nendstream")
        kids.append(
            add(
                b"<< /Type /Page /Parent %d 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 %d 0 R >> >> "
                b"/Contents %d 0 R >>" % (pages_id, font, content)
            )
        )
    assert add(b"<< /Type /Pages /Kids [%s] /Count %d >>" % (b" ".join(b"%d 0 R" % k for k in kids), len(kids))) == pages_id
    catalog = add(b"<< /Type /Catalog /Pages %d 0 R >>" % pages_id)
    out = bytearray(b"%PDF-1.4\n")
    offsets = []
    for n, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % n + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
    out += b"trailer\n<< /Size %d /Root %d 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, catalog, xref)
    return bytes(out)


def table(top: float, rows: list[tuple[str, str, str, str]]) -> list[tuple[float, float, str]]:
    """Rows of date, text, amount, balance, right-aligning the numbers by padding (Helvetica's digits are 5pt)."""
    out = []
    y = top
    for date, text, amount, balance in rows:
        if date:
            out.append((40, y, date))
        if text:
            out.append((110, y, text))
        if amount:
            out.append((420 - 5 * len(amount), y, amount))
        if balance:
            out.append((540 - 5 * len(balance), y, balance))
        y -= 14
    return out


def bank() -> bytes:
    head = [
        (40, 800, "Fictional Savings Bank"),
        (40, 786, "Account statement  1 January 2024 to 31 January 2024"),
        (40, 772, "Account number  0000-1111-22"),
        (40, 740, "Date"),
        (110, 740, "Description"),
        (390, 740, "Amount"),
        (500, 740, "Balance"),
    ]
    page1 = head + table(
        720,
        [
            ("02.01.2024", "Opening balance", "", "1,000.00"),
            ("03.01.2024", "Card payment Fernhill Market", "-89.50", "910.50"),
            ("05.01.2024", "Standing order Northwind Lettings", "-1,200.00", "-289.50"),
            ("", "Rent January, ref 42", "", ""),
            ("15.01.2024", "Transfer from Acme Ltd", "3,000.00", "2,710.50"),
        ],
    ) + [(40, 60, "Page 1 of 2")]
    page2 = [(40, 800, "Fictional Savings Bank"), (40, 786, "continued")] + table(
        760,
        [
            ("20.01.2024", "Card payment Corner Cafe", "-3.50", "2,707.00"),
            ("", "Flat white & croissant", "", ""),
            ("", "Terminal 7", "", ""),
            ("31.01.2024", "Account fee", "-5.00", "2,702.00"),
        ],
    ) + [(40, 600, "Closing balance on 31.01.2024"), (540 - 5 * 8, 600, "2,702.00"), (40, 60, "Page 2 of 2")]
    return pdf([page1, page2])


def card() -> bytes:
    return pdf(
        [
            [
                (40, 800, "Fictional Card Services"),
                (40, 786, "Statement date: 2024-02-25"),
                (40, 772, "Card ending 4321"),
                (40, 740, "Posted"),
                (110, 740, "Merchant"),
                (380, 740, "Amount (CNY)"),
                *table(
                    720,
                    [
                        ("2024-01-27", "Kestrel Taxis", "45.00", ""),
                        ("2024-02-03", "Bluebell Books", "128.40", ""),
                        ("2024-02-10", "Payment received - thank you", "-500.00", ""),
                        ("2024-02-24", "Fernhill Market", "1,036.75", ""),
                    ],
                ),
                (40, 640, "New balance"),
                (420 - 5 * 6, 640, "710.15"),
            ]
        ]
    )


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "bank-2024-01.pdf").write_bytes(bank())
    (OUT / "card-2024-02.pdf").write_bytes(card())
