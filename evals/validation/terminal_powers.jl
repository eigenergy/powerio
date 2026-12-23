# Run against the same cdylib and PowerIO.jl revision as the binding suite.
using PowerIO
using Test

function restored_links(path)
    source = PowerIO.parse(path)
    @test PowerIO.emit(source, "matpower").text == read(path, String)
    stored = PowerIO.serialize(source)
    PowerIO.deserialize(Vector{UInt8}(stored.text)).value.hvdc
end

@testset "Stored HVDC powers and retained owners" begin
    path = joinpath(@__DIR__, "..", "..", "tests", "data", "hvdc", "terminal_powers.m")
    links = restored_links(path)
    GC.gc()
    @test length(links) == 3
    expected = [(true, -97, -100, -11, 6), (true, 50, 47, 3, -8), (false, 15, 12, 4, 2)]
    for (i, row) in enumerate(expected)
        link = links[i]
        @test (link.from_bus_id, link.to_bus_id) == (30, 4)
        @test (link.in_service, link.from_active_power_mw, link.to_active_power_mw,
               link.from_reactive_power_mvar, link.to_reactive_power_mvar) == row
    end
end
