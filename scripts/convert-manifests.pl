#!/usr/bin/env perl
# PROTOTYPE (step 0): rewrite git/file/absolute-path dependencies of the assembled tree into relative path dependencies.
# Usage: convert-manifests.pl <tree root>      Prints every rewritten line (before -> after) and every dependency it could not map.
use strict; use warnings; use File::Find; use Cwd qw(abs_path); use File::Spec;
my $root = abs_path(shift // die "usage: convert-manifests.pl <tree>\n");
# 1. package name -> directory, from every Cargo.toml in the tree (first [package] name).
my (%pkg_dir, %dups);
find({ wanted => sub {
    return unless $_ eq 'Cargo.toml' && $File::Find::name !~ m{/(target|tests/data)/};
    return if $File::Find::name =~ m{third_party/rav1d/tests/};
    open my $fh, '<', $_ or return; my $in = 0; my $name;
    while (<$fh>) { if (/^\[package\]/) { $in = 1; next } if (/^\[/) { $in = 0 } if ($in && /^name\s*=\s*"([^"]+)"/) { $name = $1; last } }
    return unless defined $name;
    my $d = abs_path($File::Find::dir);
    # the vendored/forked trees win over examples and tools of the same name
    if (exists $pkg_dir{$name}) { $dups{$name} .= " $d"; return if length($d) > length($pkg_dir{$name}) }
    $pkg_dir{$name} = $d;
}, no_chdir => 0 }, $root);
# 2. repo (private path component or github repo) -> directory prefix in the tree
my %repo_dir = (
    'LucinaNet-servo' => "$root/third_party/servo", 'LucinaNet-brimstone' => "$root/third_party/brimstone",
    'LucinaNet-js' => "$root/js", 'LucinaNet-webrender' => "$root/third_party/webrender",
    'LucinaNet-wr-glyph-rasterizer' => "$root/third_party/wr-glyph-rasterizer", 'LucinaNet-fonts-rs' => "$root/fonts",
    'LucinaNet-ipc-channel' => "$root/third_party/ipc-channel",
    'LucinaNet-blitz' => "$root/third_party/blitz", 'LucinaNet-swgl' => "$root/swgl", 'LucinaOS' => "$root/lucinaos",
    'servo/stylo' => "$root/third_party/stylo", 'memorysafety/rav1d' => "$root/third_party/rav1d",
    'Hans-Halverson/indexmap-allocator-api' => "$root/third_party/indexmap-allocator-api",
);
my @manifests;
find({ wanted => sub {
    return unless m{(?:^|/)Cargo\.toml(?:\.orig)?$};
    return if $File::Find::name =~ m{third_party/rav1d/tests/} || $File::Find::name =~ m{/target/};
    push @manifests, $File::Find::name;
}, no_chdir => 1 }, $root);
my ($changed, $unmapped) = (0, 0);
for my $m (sort @manifests) {
    open my $in, '<', $m or die; my @lines = <$in>; close $in;
    my $dir = abs_path((File::Spec->splitpath($m))[1] =~ s{/$}{}r);
    my $dirty = 0;
    for my $l (@lines) {
        next if $l =~ /^\s*#/;
        next unless $l =~ /^(\s*)([A-Za-z0-9_.-]+|"[^"]+")(\s*=\s*)\{(.*)\}(\s*(?:#.*)?)$/ || $l =~ /^(\s*)(path)(\s*=\s*)"(\/home\/nez\/[^"]*)"(\s*)$/;
        my ($ind, $key, $eq, $body, $tail) = ($1, $2, $3, $4, $5);
        my $orig = $l;
        if ($key eq 'path' && $body =~ m{^/home/user/Projects/Lucina/([A-Za-z0-9_-]+)(/.*)?$}) {
            # [dependencies.x] \n path = "/home/user/..."
            my ($repo, $sub) = ($1, $2 // '');
            if (my $base = $repo_dir{$repo}) { my $rel = File::Spec->abs2rel("$base$sub", $dir); $l = "${ind}path${eq}\"$rel\"$tail\n"; }
        } else {
            my $name = $key; $name =~ s/"//g;
            my $pkg = $body =~ /package\s*=\s*"([^"]+)"/ ? $1 : $name;
            my ($repo, $target);
            if ($body =~ m{git\s*=\s*"file:///home/user/Projects/Lucina/([A-Za-z0-9_-]+)"}) { $repo = $1 }
            elsif ($body =~ m{git\s*=\s*"https://github\.com/(servo/stylo|memorysafety/rav1d|Hans-Halverson/indexmap-allocator-api)(?:\.git)?"}) { $repo = $1 }
            elsif ($body =~ m{path\s*=\s*"/home/user/Projects/Lucina/([A-Za-z0-9_-]+)(/[^"]*)?"}) {
                my ($r, $sub) = ($1, $2 // ''); if (my $base = $repo_dir{$r}) { $target = "$base$sub"; $repo = $r }
            }
            next unless $repo;
            unless ($target) {
                $target = $pkg_dir{$pkg};
                my $base = $repo_dir{$repo};
                if (!$target || !defined $base || index($target, $base) != 0) {
                    # the package is not inside the repo's tree (or unknown): try the repo root when it has the same name
                    $target = $base if defined $base && (-f "$base/Cargo.toml") && !$target;
                }
            }
            unless ($target && -d $target) { print "UNMAPPED  $m: $name ($pkg) from $repo\n"; $unmapped++; next }
            my $rel = File::Spec->abs2rel($target, $dir);
            (my $b = $body) =~ s/\bgit\s*=\s*"[^"]*"\s*,?\s*//; $b =~ s/\brev\s*=\s*"[^"]*"\s*,?\s*//; $b =~ s/\bpath\s*=\s*"[^"]*"\s*,?\s*//;
            $b =~ s/^\s+//; $b =~ s/[\s,]+$//;
            $b = $b eq '' ? "path = \"$rel\"" : "path = \"$rel\", $b";
            $l = "${ind}${key}${eq}\{ $b \}$tail\n";
        }
        if ($l ne $orig) { $dirty = 1; $changed++; (my $o = $orig) =~ s/rev\s*=\s*"([0-9a-f]{8})[0-9a-f]+"/rev=$1/; chomp $o; (my $n = $l) =~ s/\n//; print "  ", File::Spec->abs2rel($m, $root), ": $o\n      -> $n\n" }
    }
    if ($dirty) { open my $out, '>', $m or die; print $out @lines; close $out }
}
print "rewritten: $changed lines; unmapped: $unmapped\n";
print "duplicate package names (kept the shallowest): ", join(" | ", map { "$_:$dups{$_}" } sort keys %dups), "\n" if %dups;
