"""Validate and maintain the Welkin-Mind proof skill catalog (Python 3)."""
import argparse
import json
import os
from pathlib import Path
import tempfile

CATALOG = Path(__file__).resolve().with_name("catalog.json")


def read_catalog():
    data = json.loads(CATALOG.read_text(encoding="utf-8"))
    if data.get("schema_version") != 1 or not isinstance(data.get("skills"), list):
        raise ValueError("Expected schema_version 1 and a skills array.")
    ids = set()
    for skill in data["skills"]:
        for field in ("id", "version", "title", "instructions", "goal", "proof"):
            value = skill.get(field)
            if not isinstance(value, str) or not value.strip():
                raise ValueError(f"Missing or empty field: {field}")
        if not isinstance(skill.get("enabled"), bool) or skill["id"] in ids:
            raise ValueError(f"Invalid enabled flag or duplicate id: {skill['id']}")
        ids.add(skill["id"])
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("check", "list"):
        commands.add_parser(command)
    for command in ("enable", "disable"):
        commands.add_parser(command).add_argument("id")
    args = parser.parse_args()
    try:
        if args.command in ("check", "list"):
            skills = read_catalog()["skills"]
            if args.command == "check":
                print(f"{len(skills)} skills validated.")
            else:
                for skill in skills:
                    state = "enabled" if skill["enabled"] else "disabled"
                    print(f"{skill['id']}  {skill['version']}  {state}  {skill['title']}")
            return
        lock = CATALOG.with_suffix(".lock")
        lock.touch(exist_ok=False)
        try:
            data = read_catalog()
            skill = next((s for s in data["skills"] if s["id"] == args.id), None)
            if skill is None:
                raise ValueError(f"Unknown skill: {args.id}")
            skill["enabled"] = args.command == "enable"
            fd, temporary = tempfile.mkstemp(dir=CATALOG.parent)
            try:
                with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as out:
                    json.dump(data, out, indent=2, ensure_ascii=False)
                    out.write("\n")
                os.replace(temporary, CATALOG)
            finally:
                Path(temporary).unlink(missing_ok=True)
        finally:
            lock.unlink()
    except (ValueError, OSError) as exc:
        parser.exit(1, f"{exc}\n")


if __name__ == "__main__":
    main()
