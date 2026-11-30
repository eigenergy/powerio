"""Run with a frozen PowerIO wheel: prove capability refusal, including nesting."""
import argparse
import copy
import io
import json
from pathlib import Path
import powerio

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("case_ir", type=Path, help="regenerated case5 source.pio.json")
args = parser.parse_args()
record = json.loads(args.case_ir.read_text())["value"]["data"]
assert record["type"] == "powerio.BalancedAcDcNetwork"
assert len(record["value"]["equipment"]["branches"]) == 3

ROOT = Path(__file__).resolve().parents[3]
m = powerio.parse(ROOT / 'tests/data/case9.m')
doc = json.loads(powerio.serialize(m).text)
n = doc['value']['data']
t = [{'label': 't0'}]
ts = {'time_points': t, 'values': [n]}
def sc(value):
    return {'scenarios': [{'id': 's0', 'value': value}]}

records = {
    'powerio.BalancedNetwork': n,
    'powerio.OperatingPoint<powerio.BalancedNetwork>': {'network': n, 'quantities': {}},
    'powerio.TimeSeries<powerio.BalancedNetwork>': ts,
    'powerio.ScenarioSet<powerio.BalancedNetwork>': sc(n),
    'powerio.ScenarioSet<powerio.TimeSeries<powerio.BalancedNetwork>>': sc(ts),
    'powerio.ScenarioSet<powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>>': sc({'network': n, 'time_points': t, 'values': [{'quantities': {}}]}),
    'powerio.TimeSeries<powerio.OperatingPoint<powerio.BalancedNetwork>>': {'network': n, 'time_points': t, 'values': [{'quantities': {}}]},
    'powerio.ScenarioSet<powerio.OperatingPoint<powerio.BalancedNetwork>>': {'network': n, 'scenarios': [{'id': 's0', 'quantities': {}}]},
}
def replace_network(value):
    if isinstance(value, dict):
        if 'base_mva' in value and 'buses' in value:
            return record
        return {key: replace_network(child) for key, child in value.items()}
    if isinstance(value, list):
        return [replace_network(child) for child in value]
    return value

for kind, data in records.items():
    ordinary = copy.deepcopy(doc)
    ordinary.pop("source_map", None)
    ordinary['value'] = {'type': kind, 'data': data}
    powerio.deserialize(io.StringIO(json.dumps(ordinary)))
    extended = copy.deepcopy(ordinary)
    # Use the frozen wheel's own header so version rejection cannot pass the test.
    extended['value']['data'] = replace_network(data)
    try:
        powerio.deserialize(io.StringIO(json.dumps(extended)))
    except powerio.PowerIOError as error:
        assert "missing field" in str(error), (kind, error)
    else:
        raise AssertionError(f'{kind}: old reader accepted extended document')
print(f'{powerio.__version__}: {len(records)} ordinary containers accepted and all extended containers rejected')
