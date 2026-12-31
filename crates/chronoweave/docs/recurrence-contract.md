# RFC 5545 recurrence contract

Chronoweave expands recurrence properties, not complete iCalendar documents.
This map covers RRULE, RDATE, EXDATE, DTSTART, and their required value types.
The reference is [RFC 5545](https://www.rfc-editor.org/rfc/rfc5545.html).
Calendar components, alarms, event exceptions, and VTIMEZONE import are outside this contract.
The caller supplies timezone data through `TimeZoneResolver`.

Evidence names below identify executable Rust tests, not line-coverage claims.
Public tests are in `tests/`. Private engine models are in `src/rrule/cursor_model_tests.rs`.
Run all evidence with `cargo test -p chronoweave --all-features`.
Run the independent Python comparisons with `scripts/differential.py`.

## Grammar and validation

Each row cites the section that defines its requirement.
Numeric limits include the specified decimal width, sign, and allowed range.
The parser accepts rule parts in any order and writes FREQ first.
Construction rejects prohibited combinations before iteration.

| Section | Requirement | Executable evidence |
| --- | --- | --- |
| [3.1](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.1) | Case-insensitive property names and enumerated values | `recurrence::content_lines_utc_date_floating_and_bound_tzid`, `rfc_requirements::legacy_date_clock_filters_are_ignored_and_datetime_literals_are_case_insensitive` |
| 3.1 | Unfold once before decoding UTF-8 | `recurrence_conformance::nested_folds_are_unfolded_once_and_rejected_without_recursion`, `unicode_labels_survive_quoting_and_folds_within_utf8_characters` |
| 3.1 | CRLF output and recommended physical lines of at most 75 octets | `recurrence_conformance::rfc_output_folds_unicode_without_allocations_and_propagates_writer_failures` |
| 3.1, [3.2](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.2) | Parameter names, quoted values, lists, controls, and ignored unknown parameters | `rfc_requirements::unrecognized_parameters_are_ignored_only_after_validating_their_grammar`, `recurrence::content_line_rejections_keep_their_error_classifications`, `recurrence_conformance::timezone_labels_reject_every_ascii_control_character` |
| [3.2.19](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.2.19) | TZID binds local DATE-TIME, not DATE or UTC values | `recurrence::content_line_errors_are_explicit`, `quoted_timezone_parameters_bind_to_the_same_identifier`, `utc_rdates_and_exdates_can_mix_with_bound_zoned_values` |
| [3.2.20](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.2.20) | Default DATE-TIME, explicit DATE and RDATE PERIOD value types | `recurrence::content_lines_utc_date_floating_and_bound_tzid`, `recurrence_extensions::explicit_period_import_preserves_duration_endpoints_collisions_and_exclusions` |
| [3.3.4](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.3.4) | Valid Gregorian DATE and fixed-width date fields | `calendar::calendar_roundtrips_every_supported_day`, `recurrence::explicit_dates_reject_non_ascii_before_utf8_slicing`, `rule_selectors_validate_signed_unsigned_and_lexical_boundaries` |
| [3.3.5](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.3.5) | Floating, UTC, and TZID forms, without numeric UTC-offset suffixes | `recurrence::content_lines_utc_date_floating_and_bound_tzid`, `content_line_errors_are_explicit` |
| 3.3.5, [3.3.12](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.3.12) | Hour/minute bounds and permitted second-60 fallback | `recurrence_conformance::leap_second_fallback_is_shared_by_filters_dates_boundaries_and_periods` |
| [3.3.6](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.3.6) | Positive RDATE duration grammar, weeks or days, ordered time components, no years or months | `recurrence_extensions::explicit_period_import_preserves_duration_endpoints_collisions_and_exclusions`, `rfc_requirements::storage_forms_and_content_line_roundtrips_preserve_an_independent_excluded_union` |
| [3.3.9](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.3.9) | PERIOD start/end or start/positive-duration, with increasing endpoints | `recurrence_extensions::period_validation_and_zoned_metadata_roundtrip_without_losing_domains`, `shifted_gap_period_end_is_revalidated_in_utc_and_errors_fuse` |
| [3.3.10](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.3.10) | Required single FREQ and no duplicate rule parts | `recurrence::parser_rejects_invalid_and_unsupported_rules`, `recurrence_conformance::every_rrule_property_reports_the_bad_value_field_and_byte_position` |
| 3.3.10 | Seven frequencies, arbitrary part order, canonical FREQ first | `recurrence::secondly_minutely_hourly_expand_and_limit`, `recurrence_extensions::canonical_rules_roundtrip_all_filter_and_until_domains`, `rfc_requirements::legacy_date_clock_filters_are_ignored_and_datetime_literals_are_case_insensitive` |
| 3.3.10 | Positive INTERVAL, default 1, positive COUNT, and COUNT/UNTIL exclusivity | `recurrence::parser_rejects_invalid_and_unsupported_rules`, `rule_selectors_validate_signed_unsigned_and_lexical_boundaries`, `rfc_examples::published_daily_examples_include_every_date_and_the_timezone_change` |
| 3.3.10 | BYSECOND 0..60, BYMINUTE 0..59, BYHOUR 0..23, each one or two digits | `recurrence::rule_selectors_validate_signed_unsigned_and_lexical_boundaries`, `recurrence_conformance::leap_second_fallback_is_shared_by_filters_dates_boundaries_and_periods` |
| 3.3.10 | BYMONTH 1..12, BYMONTHDAY ±1..31, BYYEARDAY/BYSETPOS ±1..366, BYWEEKNO ±1..53 | `recurrence::rule_selectors_validate_signed_unsigned_and_lexical_boundaries`, `recurrence_extensions::typed_filter_replacements_are_atomic_and_validate_all_numeric_domains` |
| 3.3.10 | BYDAY names, optional signed ordinal 1..53, and ordinal frequency restrictions | `recurrence::positive_signed_date_selectors_accept_explicit_plus_signs`, `parser_rejects_invalid_and_unsupported_rules`, private `ordinal_weekdays_match_independently_sorted_month_and_year_dates` |
| 3.3.10 | BYMONTHDAY prohibited for WEEKLY, BYYEARDAY prohibited for DAILY/WEEKLY/MONTHLY, BYWEEKNO only YEARLY | `rfc_requirements::every_applicable_expansion_table_cell_has_independent_dates` |
| 3.3.10 | BYSETPOS requires another BY part and selects the complete period | `recurrence::parser_rejects_invalid_and_unsupported_rules`, `full_period_setpos_precedes_dtstart_filter` |
| 3.3.10 | DATE producers omit clock filters, legacy consumers ignore them | `rfc_requirements::legacy_date_clock_filters_are_ignored_and_datetime_literals_are_case_insensitive` |
| 3.3.10 | WKST weekday grammar and default Monday | `recurrence::parser_rejects_invalid_and_unsupported_rules`, `rfc_examples::published_weekly_examples_cover_both_wkst_choices` |

## Expansion and limitation

`rfc_requirements::every_applicable_expansion_table_cell_has_independent_dates` supplies literal dates for every applicable cell.
It also rejects every N/A cell.
The table follows RFC 5545 section 3.3.10.
E means expand, L means limit, and N means prohibited.

| Selector | SECONDLY | MINUTELY | HOURLY | DAILY | WEEKLY | MONTHLY | YEARLY |
| --- | --- | --- | --- | --- | --- | --- | --- |
| BYMONTH | L | L | L | L | L | L | E |
| BYWEEKNO | N | N | N | N | N | N | E |
| BYYEARDAY | L | L | L | N | N | N | E |
| BYMONTHDAY | L | L | L | L | N | E | E |
| BYDAY | L | L | L | L | E | Note 1 | Note 2 |
| BYHOUR | L | L | L | E | E | E | E |
| BYMINUTE | L | L | E | E | E | E | E |
| BYSECOND | L | E | E | E | E | E | E |
| BYSETPOS | L | L | L | L | L | L | L |

Note 1 limits BYDAY when BYMONTHDAY is present. Otherwise it expands weekdays within the month.
Note 2 limits BYDAY with BYYEARDAY or BYMONTHDAY.
Otherwise, BYWEEKNO expands within weeks, BYMONTH expands within months, and an unqualified YEARLY rule expands within the year.
The same test includes each note's year-day, month-day, week-number, month, and year branch.
Private `year_day_selectors_reject_dates_from_adjacent_yearly_periods` and `ordinal_weekdays_match_independently_sorted_month_and_year_dates` cover year-day intersections and ordinal scope.

| Section | Combined requirement | Executable evidence |
| --- | --- | --- |
| 3.3.10 | Apply frequency/interval, calendar selectors, clock selectors, positions, then termination | `rfc_requirements::every_applicable_expansion_table_cell_has_independent_dates`, `recurrence::full_period_setpos_precedes_dtstart_filter`, `rfc_examples::published_yearly_examples_retain_dtstart_defaults_and_leap_day_positions` |
| 3.3.10 | Missing fields inherit DTSTART rather than the query boundary | `recurrence_extensions::rule_windows_match_filtered_cursors_and_preserve_count_until_and_positions`, private `initial_periods_and_cycle_limits_follow_calendar_and_interval_models` |
| 3.3.10 | Coarse intervals expand clocks independently of DTSTART's clock residue | `recurrence_conformance::coarse_intervals_expand_hours_independently_of_the_start_hour`, `rrule_oracles::coarse_interval_clock_expansion_matches_the_independent_reference`, private `interval_residue_pruning_agrees_with_following_every_reachable_clock_tick`, Python differential cases |
| 3.3.10 | Positive/negative month days, year days, week numbers, and positions | `recurrence::signed_year_days_and_week_numbers`, `rfc_examples::published_monthly_examples_cover_ordinals_intersections_and_positions`, private `bit_ranks_and_cartesian_clock_ranks_agree_with_sorted_values` |
| 3.3.10 | WKST, multi-week intervals, four-day week one, and 52/53-week years | `rfc_examples::published_weekly_examples_cover_both_wkst_choices`, private `week_and_period_boundaries_agree_with_january_four_and_calendar_endpoints`, `recurrence::yearly_interval_uses_calendar_years_not_week_years` |
| 3.3.10 | Ignore invalid dates without consuming COUNT | `recurrence::invalid_dates_do_not_count_or_truncate`, `impossible_rules_exhaust_the_interval_residue`, `rfc_examples::published_monthly_examples_cover_ordinals_intersections_and_positions` |
| 3.3.10 | Leap years, short months, and century boundaries | `calendar::century_boundaries_and_invalid_dates`, `recurrence::signed_year_days_and_week_numbers`, Python differential century cases |

## Time domains and sets

| Section | Requirement | Executable evidence |
| --- | --- | --- |
| 3.3.10, [3.8.2.4](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.8.2.4) | DATE, floating, UTC, and zoned DTSTART use the permitted inclusive UNTIL domain | `rfc_requirements::every_dtstart_domain_checks_each_until_domain_and_preserves_query_phase`, `recurrence::utc_until_uses_resolved_instants_and_domains_are_explicit` |
| 3.3.10 | COUNT includes matching DTSTART and precedes exclusions | `rfc_requirements::storage_forms_and_content_line_roundtrips_preserve_an_independent_excluded_union`, `recurrence::explicit_gap_dtstart_uses_pre_gap_offset_and_consumes_count` |
| 3.3.5, 3.3.10 | Generated gaps skip before COUNT/BYSETPOS, explicit gaps use the pre-transition offset | `recurrence::gaps_are_ignored_before_setpos_ranking`, `explicit_gap_start_is_valid_for_setpos_but_generated_gaps_still_skip`, `recurrence_cursor::malformed_generated_gaps_and_second_pass_failures_propagate_and_fuse` |
| 3.3.5, 3.3.10 | Folds use the earlier instant, including UNTIL between the two interpretations | `recurrence::utc_until_at_new_york_fold_uses_the_earlier_resolved_instant`, `rfc_timezones::half_hour_gaps_are_removed_before_positions_and_folds_use_the_first_instant` |
| 3.3.5, 3.3.10 | Non-hour changes with both native adapters and a deterministic resolver | `rfc_timezones::half_hour_gaps_are_removed_before_positions_and_folds_use_the_first_instant`, both adapters' `lord_howe_half_hour_gap_and_fold` and `apia_full_day_gap_and_seconds_precision_history`, `policies` and `dst` tests |
| [3.8.5.1](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.8.5.1), [3.8.5.2](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.8.5.2), [3.8.5.3](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.8.5.3) | Union of DTSTART/RRULE/RDATE, duplicate removal, EXDATE precedence, original DTSTART retained | `rfc_requirements::storage_forms_and_content_line_roundtrips_preserve_an_independent_excluded_union`, `rfc_examples::published_friday_the_thirteenth_excludes_the_original_anchor`, `rrule_oracles::lazy_recurrence_set_matches_reference_including_excluded_dtstart` |
| 3.8.5.1, 3.8.5.2 | DATE versus DATE-TIME restriction and permitted UTC/TZID date-time mixtures | `recurrence::utc_rdates_and_exdates_can_mix_with_bound_zoned_values`, `content_line_errors_are_explicit`, `recurrence_extensions::dynamic_errors_and_zoned_interchange_match_the_fixed_set` |
| 3.3.6, 3.3.9, 3.8.5.2 | Positive periods, nominal days before elapsed time, and DST-sensitive endpoints | `recurrence_extensions::nominal_period_days_cross_dst_without_becoming_elapsed_day_durations`, `period_endpoint_errors_and_import_buffers_are_bounded_and_fused` |
| 3.1, 3.8.5 | Canonical and RFC output preserve set instants and period endpoints in each storage form | `rfc_requirements::storage_forms_and_content_line_roundtrips_preserve_an_independent_excluded_union`, `recurrence_conformance::rfc_output_folds_unicode_without_allocations_and_propagates_writer_failures` |

## Published example inventory

All examples use `America/New_York`, as section 3.8.5.3 specifies.
`tests/rfc_examples.rs` checks the complete published finite sequences and the published prefixes of infinite sequences.
It derives expected timezone offsets independently through `chrono-tz`.
Both optional adapters run these sequences when both features are enabled.
The hourly UNTIL example contains a conflict, described below.

| Test | Published examples covered |
| --- | --- |
| `published_daily_examples_include_every_date_and_the_timezone_change` | Daily COUNT 10, daily UNTIL December 24, every other day, every ten days COUNT 5, every January for three years with both alternative rules |
| `published_weekly_examples_cover_both_wkst_choices` | Weekly COUNT 10, weekly UNTIL, every other week, Tuesday/Thursday for five weeks with both alternatives, alternate Monday/Wednesday/Friday, alternate Tuesday/Thursday COUNT 8, both WKST examples |
| `published_monthly_examples_cover_ordinals_intersections_and_positions` | First Friday COUNT and UNTIL, alternate first/last Sunday, second-last Monday, third-last month day, days 2/15, first/last month day, 18-month interval, alternate-month Tuesdays, first Saturday after Sunday, third selected weekday, second-last business day, invalid February 30 |
| `published_yearly_examples_retain_dtstart_defaults_and_leap_day_positions` | June/July, alternate January/February/March, days 1/100/200, twentieth Monday, week 20 Monday, March Thursdays, summer Thursdays, election day |
| `published_subdaily_examples_and_normative_utc_until` | Three-hour interval, fifteen-minute interval, ninety-minute interval, daily twenty-minute windows with both alternative rules |
| `published_friday_the_thirteenth_excludes_the_original_anchor` | Friday the thirteenth with the original DTSTART excluded |

The hourly example prints 09:00, 12:00, and 15:00 EDT but sets UNTIL to 17:00Z.
That UTC boundary is 13:00 EDT.
The test retains this disagreement and expects 09:00 and 12:00 under the normative UTC UNTIL rule in section 3.3.10.
It does not alter the timezone assumption to make the published list pass.

## Defined limits and nonstandard behavior

No row above relies on an unverified standard requirement.
The map records the following limits separately from recurrence semantics.
They do not establish support for complete iCalendar document processing.
Future RFC changes require new evidence rather than an automatic conformance claim.

The supported Gregorian years are 1 through 9999.
Results use whole seconds. RFC second 60 becomes 59, including BYSECOND, UNTIL, and explicit periods.
COUNT and INTERVAL fit positive `u32` values.
Fixed sets enforce their const-generic capacities. Runtime-sized sets enforce caller-selected limits.
Folded imports enforce the selected buffer capacity.

TZID lookup, VTIMEZONE compilation, and component-level DTEND/DUE/DURATION propagation belong to the caller.
The period feature retains explicit RDATE periods, not recurring component durations.
DATE subdaily rules are rejected. Applications must use day-or-coarser rules for all-day recurrences.
Negative durations are not accepted by the positive duration type used for RDATE periods.

RFC 5545 leaves multiple RRULE properties and nonmatching DTSTART undefined.
Chronoweave extends these cases with a lazy rule union and a DTSTART lower bound.
A set includes its original DTSTART unless excluded, even when a rule does not match it.
Coincident explicit periods keep the first inserted endpoint.
These policies are extensions, not conclusions drawn from an RFC oracle.

Canonical configuration text uses LF and does not fold.
`format_rfc` uses CRLF and folds physical lines at 75 octets without splitting UTF-8 characters.
Unknown IANA and extension parameters are ignored after grammar validation and are not preserved on export.
Alternative cron gap/fold policies do not change RFC rule behavior.
