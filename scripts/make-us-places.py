#!/usr/bin/env python3
"""Makes src-tauri/data/us-places.tsv, the list of US places Local news knows.

Run it only to remake the list from newer Census Bureau files:

    python3 scripts/make-us-places.py <folder>

<folder> holds three files from census.gov, all in the public domain:
    2024_Gaz_place_national.txt     (Gazetteer Files, Places)
    2024_Gaz_counties_national.txt  (Gazetteer Files, Counties)
    sub-est2024.csv                 (City and Town Population Totals)

Each line of the list: kind (P place, C county), state, name, latitude,
longitude, population. A place the Bureau gives no estimate for has 0.
"""
import csv
import sys
from pathlib import Path

# What the Bureau appends to a place's name to say what kind of place it is.
KINDS = {
    "city", "town", "village", "borough", "CDP", "municipality", "township", "corporation",
    "government", "metropolitan", "unified", "consolidated", "metro", "urban", "county",
    "comunidad", "zona", "urbana", "(balance)",
}


def plain(name: str) -> str:
    words = name.split()
    while len(words) > 1 and words[-1] in KINDS:
        words.pop()
    return " ".join(words)


def main(folder: Path) -> None:
    population = {}
    with open(folder / "sub-est2024.csv", encoding="latin-1", newline="") as file:
        for row in csv.DictReader(file):
            if row["SUMLEV"] == "162":
                population[row["STATE"] + row["PLACE"]] = int(row["POPESTIMATE2024"])

    lines = []
    seen = set()
    with open(folder / "2024_Gaz_place_national.txt", encoding="utf-8") as file:
        header = [name.strip() for name in file.readline().split("\t")]
        rows = [dict(zip(header, (cell.strip() for cell in line.split("\t")))) for line in file]
    # The larger of two places with one name in one state is the one kept.
    rows.sort(key=lambda row: -population.get(row["GEOID"], 0))
    for row in rows:
        name = plain(row["NAME"])
        if (row["USPS"], name) in seen:
            continue
        seen.add((row["USPS"], name))
        lines.append(("P", row["USPS"], name, row["INTPTLAT"], row["INTPTLONG"], population.get(row["GEOID"], 0)))

    with open(folder / "2024_Gaz_counties_national.txt", encoding="utf-8") as file:
        header = [name.strip() for name in file.readline().split("\t")]
        for line in file:
            row = dict(zip(header, (cell.strip() for cell in line.split("\t"))))
            lines.append(("C", row["USPS"], row["NAME"], row["INTPTLAT"], row["INTPTLONG"], 0))

    lines.sort(key=lambda line: (line[1], line[0], line[2]))
    out = Path(__file__).resolve().parent.parent / "src-tauri" / "data" / "us-places.tsv"
    out.parent.mkdir(exist_ok=True)
    with open(out, "w", encoding="utf-8") as file:
        for kind, state, name, lat, lon, people in lines:
            file.write(f"{kind}\t{state}\t{name}\t{float(lat):.4f}\t{float(lon):.4f}\t{people}\n")
    print(f"{len(lines)} places and counties written to {out}")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
