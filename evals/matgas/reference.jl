using GasModels, JSON

source, output = ARGS
@assert realpath(joinpath(source, "src", "GasModels.jl")) == realpath(pathof(GasModels))
@assert pkgversion(GasModels) == v"0.13.5"
fixtures = joinpath(source, "test", "data", "matgas")
reference = Dict()
for name in ["case-6", "case-6-ne", "case-6-storage", "direction", "gaslib-40-E", "A1"]
    cp(joinpath(fixtures, name * ".m"), joinpath(output, name * ".m"))
end
text(name) = read(joinpath(output, name * ".m"), String)
write(joinpath(output, "fallback.m"), replace(text("gaslib-40-E"), r"(?m)^mgc.sound_speed\s*=.*$" => ""))
devices = replace(text("direction"), r"(?s)mgc.resistor\s*=\s*\[.*?\];" => "")
devices = replace(devices, r"(60\s+1\s+62\s+1[^\S\r\n]*)" => s"\1\n61 1 62 0")
write(joinpath(output, "devices.m"), replace(devices, r"(?m)^(50\s+1\s+52[^\r\n]*?)\s*$" => s"\1 2\n"))
for (name, pu, node, pipe, transfer) in [
    ("signed_si", 0, "100000 500000 300000", "1000 .02 100000 500000", "-8 10 0 1 1 3 2"),
    ("signed_pu", 1, "1 5 3", "2 .02 1 5", "-.8 1 0 1 1 30 20")
]
    settings = (; gas_specific_gravity=.6, specific_heat_capacity_ratio=1.4,
        temperature=300, compressibility_factor=.8, units="'si'",
        base_flow=10, base_length=500, base_pressure=100000, is_per_unit=pu)
    open(joinpath(output, name * ".m"), "w") do io
        println(io, "function mgc = signed")
        for (key,value) in pairs(settings)
            println(io, "mgc.", key, " = ", value, ";")
        end
        println(io, "mgc.junction = [\n1 $node 1 1\n2 $node 0 1\n];")
        println(io, "mgc.pipe = [\n1 1 2 .5 $pipe 1\n];")
        println(io, "mgc.transfer = [\n8 1 $transfer\n];")
    end
end
GasModels.write_matgas(joinpath(output, "writer.m"), GasModels.parse_matgas(joinpath(output, "case-6.m")), 16)
for file in filter(f -> endswith(f, ".m"), readdir(output))
    data = GasModels.parse_matgas(joinpath(output, file))
    data["_bar_resistance"] = Dict(k => 1e-10 / GasModels._calc_pipe_resistance(p, 1., 1., 1., data["sound_speed"])
        for (k,p) in data["pipe"] if p["friction_factor"] > 0 && p["length"] > 0)
    reference[splitext(file)[1]] = data
end
open(io -> JSON.print(io, reference), joinpath(output, "reference.json"), "w")
