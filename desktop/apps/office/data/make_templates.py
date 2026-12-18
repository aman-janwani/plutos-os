#!/usr/bin/env python3
"""Writes the templates Office's Home offers under "From a template".

Run from anywhere: `python3 desktop/apps/office/data/make_templates.py`.
Each file is Plutos's own container (a zip holding body.json) in the document,
spreadsheet or slide format, so Docs, Sheets and Slides open it like any file
they made. The Rust test `templates_load_and_validate` (apps/office/tests)
reads every file back through the real loader and validator.
"""
import json
import pathlib
import zipfile

OUT = pathlib.Path(__file__).resolve().parent / "templates"
OUT.mkdir(exist_ok=True)

RUST = {"r": 0x8E, "g": 0x3B, "b": 0x22}  # --rust, 7.0:1 on a white page


def write(name, body):
    path = OUT / name
    # A fixed timestamp keeps the file the same each run.
    info = zipfile.ZipInfo("body.json", date_time=(2026, 12, 13, 0, 0, 0))
    info.compress_type = zipfile.ZIP_DEFLATED
    info.external_attr = 0o644 << 16
    with zipfile.ZipFile(path, "w") as z:
        z.writestr(info, json.dumps(body, ensure_ascii=False, separators=(",", ":")))
    print("wrote", path.name)


# ---------------------------------------------------------------- documents

def run(text, **kw):
    return {"text": text, **kw}


def h(level, text):
    return {"type": "heading", "level": level, "runs": [run(text, color=RUST) if level == 1 else run(text)]}


def p(*runs, align="Left"):
    return {"type": "paragraph", "align": align, "runs": [r if isinstance(r, dict) else run(r) for r in runs]}


def hint(text):
    """Guidance in italics: the writer replaces it."""
    return p(run(text, italic=True))


def ol(*items):
    return {"type": "list", "ordered": True, "items": [[run(i)] for i in items]}


def ul(*items):
    return {"type": "list", "ordered": False, "items": [[run(i)] for i in items]}


def table(header, *rows):
    cells = [[[run(c, bold=True)] for c in header]]
    cells += [[[run(c)] for c in r] for r in rows]
    return {"type": "table", "header_rows": 1, "rows": cells}


def doc(title, blocks):
    return {"format_version": 1, "title": title, "page": "A4", "blocks": blocks}


letter = doc("Letter", [
    p("Your name", align="Right"),
    p("Your address", align="Right"),
    p("Your phone or email", align="Right"),
    p("The date", align="Right"),
    p("Name of the person you are writing to"),
    p("Their address"),
    p("Dear (their name),"),
    p(run("About: ", bold=True), "what this letter is about, in a few words"),
    hint("Start with why you are writing, in one or two sentences."),
    hint("Then the details: what happened, when, and any number they need to find it (an order, an account or a booking)."),
    hint("End with what you would like to happen next, and by when."),
    p("Thank you for your time."),
    p("Yours sincerely,"),
    hint("Sign here if you print it"),
    p("Your name"),
])

cv = doc("CV", [
    h(1, "Your name"),
    p(run("Phone: ", bold=True), "your number   ", run("Email: ", bold=True), "your address   ",
      run("Lives in: ", bold=True), "town or city"),
    h(2, "About me"),
    hint("Two or three sentences: what you do, what you are good at, and the kind of work you want next."),
    h(2, "Experience"),
    p(run("Job title, where you worked", bold=True)),
    p(run("Start month and year to end month and year", italic=True)),
    ul("What you did, starting with a verb: ran, built, sold, looked after", "Something you made better, with a number if you have one"),
    p(run("The job before that, where you worked", bold=True)),
    p(run("Start month and year to end month and year", italic=True)),
    ul("What you did", "What you are proud of"),
    h(2, "Education and training"),
    table(["Year", "What you finished", "Where"], ["", "", ""], ["", "", ""]),
    h(2, "Skills"),
    ul("A skill the job asks for", "A tool or machine you know well", "Languages you speak, and how well"),
    h(2, "References"),
    hint("Two people who know your work, with how to reach them. Ask them first. Or write: available if you ask."),
])

essay = doc("Essay", [
    h(1, "Essay title"),
    p(run("By: ", bold=True), "your name   ", run("Date: ", bold=True), "date"),
    h(2, "Introduction"),
    hint("Start with something that makes the reader want to know more. Give a little background. "
         "End with your main point: the one sentence your whole essay argues."),
    h(2, "First argument"),
    hint("Point: say what this paragraph is about. Evidence: a fact, a quotation or an example. "
         "Explain: why it proves your point. Link: how it leads to your main point."),
    h(2, "Second argument"),
    hint("Point, evidence, explain, link."),
    h(2, "Third argument"),
    hint("Point, evidence, explain, link. Put your strongest argument first or last."),
    h(2, "The other side"),
    hint("What would someone who disagrees say? Answer them fairly, then say why you still think you are right."),
    h(2, "Conclusion"),
    hint("Say your main point again in new words. Sum up your arguments in a line each. "
         "End with what it means, not with new evidence."),
    h(2, "References"),
    hint("Every book, article or site you used, with the page or the web address."),
])

write("letter.pikkodoc", letter)
write("cv.pikkodoc", cv)
write("essay.pikkodoc", essay)


# -------------------------------------------------------------- spreadsheets

def cell(row, col, text, fmt="General", bold=False):
    return {"row": row, "col": col, "input": text, "fmt": fmt, "bold": bold}


def sheet(name, widths, cells, charts=()):
    return {"name": name, "col_widths": widths, "cells": cells, "charts": list(charts)}


def book(title, sheets):
    return {"format_version": 1, "title": title, "sheets": sheets}


# Every column in the grid is as wide as about 12 letters, so labels are short.
# Money has no sign (Number2): the same sheet works in any currency.
MONEY = "Number2"

# Invoice
inv = [cell(0, 0, "Invoice", bold=True),
       cell(1, 0, "Invoice no."), cell(1, 1, "a number"),
       cell(2, 0, "Date"), cell(2, 1, "the date"),
       cell(3, 0, "Pay by"), cell(3, 1, "the date"),
       cell(5, 0, "From", bold=True), cell(5, 2, "To", bold=True)]
for i, (ours, theirs) in enumerate([("Your name", "Their name"), ("Address", "Address"), ("Email", "Email")]):
    inv += [cell(6 + i, 0, ours), cell(6 + i, 2, theirs)]
inv += [cell(10, i, t, bold=True) for i, t in enumerate(["Description", "Quantity", "Price", "Amount"])]
lines = [("Item or work", "2", "50"), ("Item or work", "1", "120"), ("Item or work", "3", "15"),
         ("", "", ""), ("", "", ""), ("", "", "")]
for i, (what, qty, price) in enumerate(lines):
    r = 11 + i
    if what:
        inv += [cell(r, 0, what), cell(r, 1, qty), cell(r, 2, price, MONEY)]
    # A line without both a quantity and a price shows nothing, not 0.00.
    inv.append(cell(r, 3, f'=IF(OR(B{r + 1}="",C{r + 1}=""),"",B{r + 1}*C{r + 1})', MONEY))
inv += [cell(18, 2, "Subtotal"), cell(18, 3, "=SUM(D12:D17)", MONEY),
        cell(19, 2, "Tax rate"), cell(19, 3, "0.1", "Percent"),
        cell(20, 2, "Tax"), cell(20, 3, "=ROUND(D19*D20,2)", MONEY),
        cell(21, 2, "Total", bold=True), cell(21, 3, "=D19+D21", MONEY, True),
        cell(23, 0, "How to pay", bold=True), cell(24, 0, "Bank details"), cell(25, 0, "Thank you")]
write("invoice.pikkosheet", book("Invoice", [sheet("Invoice", [220, 110, 150, 110], inv)]))

# Budget
bud = [cell(0, 0, "My budget", bold=True), cell(1, 0, "Month"), cell(1, 1, "the month"),
       cell(3, 0, "Money in", bold=True), cell(3, 1, "Planned", bold=True), cell(3, 2, "Actual", bold=True),
       cell(3, 3, "Difference", bold=True)]
income = [("Pay", 3000), ("Other income", 200), ("Gifts", 0)]
for i, (n, v) in enumerate(income):
    r = 4 + i
    bud += [cell(r, 0, n), cell(r, 1, str(v), MONEY), cell(r, 2, str(v), MONEY),
            cell(r, 3, f"=C{r + 1}-B{r + 1}", MONEY)]
bud += [cell(7, 0, "Total in", bold=True), cell(7, 1, "=SUM(B5:B7)", MONEY, True),
        cell(7, 2, "=SUM(C5:C7)", MONEY, True), cell(7, 3, "=C8-B8", MONEY, True)]
bud += [cell(9, 0, "Money out", bold=True), cell(9, 1, "Planned", bold=True), cell(9, 2, "Actual", bold=True),
        cell(9, 3, "Difference", bold=True)]
spend = [("Home", 1000), ("Food", 450), ("Bills", 250), ("Travel", 200), ("Health", 100), ("Fun", 200),
         ("Savings", 300)]
for i, (n, v) in enumerate(spend):
    r = 10 + i
    bud += [cell(r, 0, n), cell(r, 1, str(v), MONEY), cell(r, 2, "0", MONEY),
            cell(r, 3, f"=B{r + 1}-C{r + 1}", MONEY)]
bud += [cell(17, 0, "Total out", bold=True), cell(17, 1, "=SUM(B11:B17)", MONEY, True),
        cell(17, 2, "=SUM(C11:C17)", MONEY, True), cell(17, 3, "=B18-C18", MONEY, True)]
bud += [cell(19, 0, "What is left", bold=True), cell(19, 1, "=B8-B18", MONEY, True),
        cell(19, 2, "=C8-C18", MONEY, True),
        cell(20, 0, "Overspent?"), cell(20, 2, '=IF(C20<0,"Yes","No")')]
# Difference is Actual - Planned for money in and Planned - Actual for money
# out, so above zero is good in both. One short word a cell, read across.
bud += [cell(22, i, t) for i, t in enumerate(["Difference:", "above zero", "is good, in", "and out."])]
write("budget.pikkosheet", book("Budget", [
    sheet("Budget", [190, 110, 110, 110], bud,
          [{"kind": "Pie", "title": "Where the money goes",
            "series": [{"name": "Planned", "values": "B11:B17", "labels": "A11:A17"}], "anchor": [3, 5]}]),
]))


# -------------------------------------------------------------------- slides

def runs(t):
    return [run(t)]


def slide(layout, title, body=(), right=(), notes=""):
    return {"layout": layout, "title": runs(title), "body": [runs(b) for b in body],
            "right": [runs(r) for r in right], "image": None, "notes": notes}


deck = {"format_version": 1, "title": "Presentation", "theme": "Pikko", "slides": [
    slide("Title", "Title of your talk", ["Your name and the date"],
          notes="Say hello, say your name, and say what you will talk about in one sentence."),
    slide("TitleBody", "What we will cover",
          ["The question we asked", "What we found out", "Why it matters", "What to remember"],
          notes="Keep this slide short. Four points at most, so people know where you are going."),
    slide("Section", "The question", ["What did we want to know?"]),
    slide("TitleBody", "Why it matters",
          ["Who is affected, and how", "One fact or number that makes people care", "What happens if we ignore it"],
          notes="One idea per line. If you can say it in five words, do."),
    slide("TwoColumn", "Before and after",
          ["Before", "What things were like", "Add a number or an example"],
          ["After", "What changed", "Add a number or an example"],
          notes="Put two things side by side that you want people to compare."),
    slide("Section", "What we found", ["The evidence"]),
    slide("TitleBody", "Our results",
          ["Finding one, with a number", "Finding two, with a number", "The surprise, if there was one"],
          notes="Say each number out loud and say what it means. Do not just read the slide."),
    slide("TitleBody", "Summary",
          ["The question, in one line", "The answer, in one line", "What to do next"],
          notes="If people remember only this slide, it should be enough."),
    slide("Title", "Thank you", ["Any questions?"],
          notes="Smile, stop talking, and wait. Count to five before you answer the first question."),
]}
write("presentation.pikkoslides", deck)
