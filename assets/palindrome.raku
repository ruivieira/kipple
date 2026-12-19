#!/usr/bin/env raku
# @description Is a word a palindrome?
# @param word - Word to test
my $w = (@*ARGS[0] // "").lc;
say "$w ", $w eq $w.flip ?? "is" !! "is not", " a palindrome";
