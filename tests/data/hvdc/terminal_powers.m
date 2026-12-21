function mpc = terminal_powers
% Synthetic two-bus HVDC sign checks. SPDX-License-Identifier: MIT OR Apache-2.0
mpc.version = '2';
mpc.baseMVA = 100;
mpc.bus = [
    30 3 0 0 0 0 1 1 0 110 1 1.1 0.9;
     4 1 0 0 0 0 1 1 0 110 1 1.1 0.9;
];
mpc.gen = [
    30 40 7 100 -100 1 100 1 200 0;
];
mpc.branch = [
    30 4 0.01 0.1 0 250 250 250 0 0 1 -360 360;
];
% f t status pf pt qf qt vf vt pmin pmax qminf qmaxf qmint qmaxt loss0 loss1
mpc.dcline = [
    30 4 1 -97 -100 -11 6 1 1 -140 80 -16 19 -23 29 3 0;
    30 4 1  50   47   3 -8 1 1   0 80  -6 10 -15 12 3 0;
    30 4 0  15   12   4  2 1 1   0 80  -9  9  -5  5 3 0;
];
