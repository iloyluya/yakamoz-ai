"""Yakamoz arama deneyini etiketli soru listesi üzerinde çalıştırır."""
import argparse
import csv
import json
import statistics
import subprocess
from pathlib import Path


def evaluate(results, gold, k):
    remaining = set(gold)
    hit_ranks = []
    for rank, passage in enumerate(results[:k], 1):
        matches = sorted(
            (source, page)
            for source, page in remaining
            if source == passage["kaynak"] and passage["sayfa_bas"] <= page <= passage["sayfa_son"]
        )
        if matches:
            remaining.remove(matches[0])
            hit_ranks.append(rank)
    return {
        "precision_at_k": len(hit_ranks) / k,
        "recall_at_k": len(hit_ranks) / len(gold) if gold else None,
        "mrr": 1 / hit_ranks[0] if hit_ranks else 0,
        "retrieval_abstention_correct": (not results) == (not gold),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dataset", type=Path)
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--indeks", type=Path, required=True)
    parser.add_argument("--gomme-model", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="JSON ve CSV çıktı öneki")
    parser.add_argument("-k", type=int, default=4)
    parser.add_argument("--esikler", nargs="+", default=["none", "0.40", "0.50", "0.60"])
    args = parser.parse_args()
    if args.k < 1:
        parser.error("k pozitif olmalı")
    dataset = json.loads(args.dataset.read_text(encoding="utf-8-sig"))
    questions = dataset["sorular"]
    if not questions or len({q["id"] for q in questions}) != len(questions):
        parser.error("soru listesi boş veya kimlikleri tekrar ediyor")
    rows = []
    summary = []
    for method in ("vector", "hybrid"):
        for threshold in args.esikler:
            group = []
            for query in questions:
                command = [
                    str(args.exe.resolve()), "--indeks", str(args.indeks.resolve()),
                    "--gomme-model", str(args.gomme_model.resolve()),
                    "ara", "--json", "-k", str(args.k), "--",
                    query["soru"],
                ]
                options = ["--hibrit"] if method == "hybrid" else []
                if threshold != "none":
                    options.extend(["--esik", threshold])
                command[-2:-2] = options
                output = subprocess.run(command, check=True, capture_output=True, encoding="utf-8", timeout=180)
                results = json.loads(output.stdout)
                gold = {(x["kaynak"], x["sayfa"]) for x in query["ilgili"]}
                metrics = evaluate(results, gold, args.k)
                group.append({"id": query["id"], "method": method, "threshold": threshold, **metrics})
            rows.extend(group)
            summary.append({
                "method": method, "threshold": threshold, "n": len(group),
                **{
                    key: statistics.mean(values) if values else None
                    for key in metrics
                    for values in [[row[key] for row in group if row[key] is not None]]
                },
            })
    args.out.with_suffix(".json").write_text(json.dumps({
        "dataset": str(args.dataset), "synthetic": dataset["sentetik"], "k": args.k,
        "embedding": args.gomme_model.name, "summary": summary, "queries": rows,
    }, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    with args.out.with_suffix(".csv").open("w", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)


if __name__ == "__main__":
    main()
