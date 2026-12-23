# Execute the exact Julia example shared by the README and mdBook.
root = normpath(joinpath(@__DIR__, "..", ".."))
guide = read(joinpath(root, "README.md"), String)
example = match(r"<!-- ANCHOR: case9-julia -->\s+```julia\n(.*?)```\s+<!-- ANCHOR_END: case9-julia -->"s, guide)
isnothing(example) && error("missing case9-julia example")
mktempdir() do work
    cp(joinpath(root, "tests", "data", "case9.m"), joinpath(work, "case9.m"))
    cd(work) do
        Base.include_string(Main, example.captures[1], "README.md")
        @assert read("copy.m") == read("case9.m")
    end
end
