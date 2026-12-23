"""Write fresh PowerModels cases for comparison with make_per_unit!."""

import io
import json
import sys
from pathlib import Path

import powerio


def generate(seed):
    for base in (1, 100):
        for pu in (0, 1):
            row = json.loads(seed.read_text())
            row.update(baseMVA=base, per_unit=bool(pu), dcline={})
            row["branch"]["1"].update(c_rating_a=50, c_rating_b=60, c_rating_c=70)
            # Exercise all combinations of availability and position.
            row["switch"]["1"].update(current_rating=40, status=int(base == 100), state=pu)
            row["storage"]["1"]["current_rating"] = 20
            path = seed.with_suffix(f".currents-{base}-{pu}.json")
            path.write_text(json.dumps(row))
            module = powerio.parse(path, format="powermodels-json")
            restored = powerio.deserialize(io.StringIO(powerio.serialize(module).text))
            out = powerio.emit(restored, "powermodels-json")
            path.with_suffix(".fresh.json").write_text(out.text)


if __name__ == "__main__":
    generate(Path(sys.argv[1]))
