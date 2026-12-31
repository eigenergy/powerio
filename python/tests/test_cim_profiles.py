"""Read-only CIM statements before electrical conversion."""

from xml.etree import ElementTree as ET

import pytest

import powerio

ROOT = """<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
                   xmlns:cim="http://iec.ch/TC57/CIM100#">"""
EQ = """<cim:ConformLoad rdf:ID="_load">
    <cim:IdentifiedObject.name>A &amp; B</cim:IdentifiedObject.name>
    <cim:Equipment.EquipmentContainer rdf:resource="#_level"/>
</cim:ConformLoad>"""
SSH = """<cim:Equipment rdf:about="#_load">
    <cim:Equipment.inService>true</cim:Equipment.inService>
</cim:Equipment>
<cim:ConformLoad rdf:about="urn:uuid:load">
    <cim:EnergyConsumer.p>0</cim:EnergyConsumer.p>
</cim:ConformLoad>"""


def profile(body):
    return ROOT + body + "</rdf:RDF>"


def test_merge_query_and_regenerate(tmp_path):
    inputs = tmp_path / "input"
    inputs.mkdir()
    for filename, content in (("1-ssh.xml", SSH), ("2-eq.xml", EQ)):
        (inputs / filename).write_text(profile(content))
    data = powerio.CimProfiles.read(inputs)
    assert len(data) == data.count_type("ConformLoad") == 1
    assert data.ids("ConformLoad") == ["load"]
    assert data.count_property("EnergyConsumer.p") == 1
    assert data.count_property("SvVoltage.v") == 0
    assert data.values("load", "EnergyConsumer.p") == ["0"]
    assert data.values("load", "Equipment.inService") == ["true"]
    assert data.values("load", "IdentifiedObject.name") == ["A & B"]
    assert data.values("load", "Equipment.EquipmentContainer") == ["#_level"]
    assert data.values("absent", "EnergyConsumer.p") == []
    (inputs / "1-ssh.xml").unlink()
    assert powerio.CimProfiles.read(inputs).count_property("EnergyConsumer.p") == 0
    output = tmp_path / "out"
    data.write(output)
    assert sorted(p.name for p in output.iterdir()) == ["1-ssh.xml", "2-eq.xml"]
    assert (output / "2-eq.xml").read_text() != profile(EQ)
    assert ET.parse(output / "2-eq.xml").getroot()[0][0].text == "A & B"
    assert powerio.CimProfiles.read(output).values("load", "EnergyConsumer.p") == ["0"]
    with pytest.raises(powerio.PowerIOError, match="already exists"):
        data.write(output)


@pytest.mark.parametrize(
    "xml",
    [
        profile(EQ + EQ),
        profile(EQ.replace("&amp;", "&undeclared;")),
        profile(EQ.replace("#_level", "#_level&amp")),
        profile(EQ.replace("&amp;", "&#1;")),
        profile(EQ.replace("&amp;", "\x00")),
        '<?xml version="1.0" encoding="ISO-8859-1"?>' + profile(EQ),
        '<?xml version="1.1"?>' + profile(EQ.replace("A &amp; B", "A\u0085B")),
        profile(EQ.replace("A &amp; B", "<cim:Nested/>")),
        profile(EQ.replace("</cim:ConformLoad>", "</cim:Other>")),
        profile(EQ.replace('rdf:ID="_load"', 'rdf:ID="_load" xmlns:cim="urn:other"')),
        "<!DOCTYPE rdf:RDF>" + profile(EQ),
    ],
)
def test_rejects_invalid_or_unsupported_input(tmp_path, xml):
    (tmp_path / "profile.xml").write_text(xml)
    with pytest.raises(powerio.PowerIOError):
        powerio.CimProfiles.read(tmp_path)


def test_mixed_versions_and_total_acquisition_budget(tmp_path, monkeypatch):
    (tmp_path / "eq.xml").write_text(profile(EQ))
    (tmp_path / "ssh.xml").write_text(
        profile(SSH).replace("CIM100#", "2013/CIM-schema-cim16#")
    )
    with pytest.raises(powerio.PowerIOError, match="mixed CIM"):
        powerio.CimProfiles.read(tmp_path)
    (tmp_path / "ssh.xml").write_text(profile(SSH))
    monkeypatch.setenv(
        "POWERIO_MAX_REFERENCED_BYTES", str(len(profile(EQ)) + len(profile(SSH)) - 1)
    )
    with pytest.raises(powerio.PowerIOError):
        powerio.CimProfiles.read(tmp_path)


def test_literal_line_breaks_and_fragment_ids(tmp_path):
    inputs = tmp_path / "in"
    inputs.mkdir()
    eq = EQ.replace("A &amp; B", "A\r\nB\rC&#13;&amp;&lt;")
    ssh = SSH.replace("#_load", "http://example.org/case#_load")
    (inputs / "source.xml").write_bytes(profile(eq + ssh).encode())
    data = powerio.CimProfiles.read(inputs)
    assert len(data) == 1
    assert data.values("load", "IdentifiedObject.name") == ["A\nB\nC\r&<"]
    out = tmp_path / "out"
    data.write(out)
    assert ET.parse(out / "source.xml").getroot()[0][0].text == "A\nB\nC\r&<"


def test_attribute_whitespace_and_references_round_trip(tmp_path):
    source = tmp_path / "in"
    source.mkdir()
    eq = EQ.replace(' rdf:ID="_load">', '\n  rdf:ID = "_lo&#97;d" >').replace(
        ' rdf:resource="#_level"/>',
        '\t rdf:resource = "https://example.org/a?x=1&amp;y=&quot;2&quot;&#10;\tz" />',
    )
    (source / "eq.xml").write_text(profile(eq).replace("</rdf:RDF>", "</rdf:RDF\t>"))
    (source / "ssh.xml").write_text(profile(SSH.replace("#_load", "&#35;_load")))
    profiles = powerio.CimProfiles.read(source)
    out = tmp_path / "out"
    profiles.write(out)
    for path in source.glob("*.xml"):
        expected = [elem.attrib for elem in ET.parse(path).iter()]
        assert [elem.attrib for elem in ET.parse(out / path.name).iter()] == expected
    for data in (profiles, powerio.CimProfiles.read(out)):
        assert len(data) == 1
        assert data.ids("ConformLoad") == ["load"]
        assert data.values("load", "Equipment.inService") == ["true"]
        assert data.values("load", "Equipment.EquipmentContainer") == [
            'https://example.org/a?x=1&y="2"\n z'
        ]


def test_header_and_object_must_not_share_a_query_key(tmp_path):
    root = ROOT.replace(
        "<rdf:RDF",
        '<rdf:RDF xmlns:md="http://iec.ch/TC57/61970-552/ModelDescription/1#"',
    )
    header = '<md:FullModel rdf:about="urn:uuid:load"/>'
    (tmp_path / "eq.xml").write_text(root + header + EQ + "</rdf:RDF>")
    with pytest.raises(powerio.PowerIOError, match="model header and object"):
        powerio.CimProfiles.read(tmp_path)


def test_refuses_to_skip_archived_profiles(tmp_path):
    (tmp_path / "eq.xml").write_text(profile(EQ))
    (tmp_path / "ssh.zip").write_bytes(b"archive")
    with pytest.raises(powerio.PowerIOError, match="unpack ZIP"):
        powerio.CimProfiles.read(tmp_path)
