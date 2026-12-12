import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { untrack } from "svelte";
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'value',
	'min',
	'max',
	'month',
	'actions',
	'style',
	'width',
	'height',
	'minWidth',
	'minHeight',
	'maxWidth',
	'maxHeight',
	'grow',
	'shrink',
	'basis',
	'alignSelf',
	'order',
	'widthPercent',
	'heightPercent',
	'a11y'
]);

var root_1 = $.from_html(`<span> </span>`);
var root_2 = $.from_html(`<button type="button" role="gridcell"> </button>`);
var root_3 = $.from_html(`<div class="wx-calendar-week svelte-x9py1i" role="row"></div>`);
var root_4 = $.from_html(`<div><div class="wx-calendar-head svelte-x9py1i"><button type="button" class="wx-calendar-nav svelte-x9py1i" aria-label="上个月">‹</button> <span class="wx-calendar-title svelte-x9py1i"> </span> <button type="button" class="wx-calendar-nav svelte-x9py1i" aria-label="下个月">›</button></div> <div class="wx-calendar-weekdays svelte-x9py1i" aria-hidden="true"></div> <div class="wx-calendar-grid svelte-x9py1i" role="grid"></div></div>`);

export default function Calendar($$anchor, $$props) {
	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, ""),
		rest = $.rest_props($$props, rest_excludes);

	const WEEKDAYS = ["日", "一", "二", "三", "四", "五", "六"];

	function parse(value) {
		const match = (/^(\d{4})-(\d{2})-(\d{2})$/).exec(value);

		if (match === null) return null;

		const year = Number(match[1]);
		const month = Number(match[2]) - 1;
		const day = Number(match[3]);

		if (!Number.isFinite(year) || !Number.isFinite(month) || !Number.isFinite(day)) return null;

		return { year, month, day };
	}

	function iso(year, month, day) {
		return `${year}-${String(month + 1).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
	}

	const initial = untrack(() => parse(value()) ?? parse(`${$$props.month ?? ""}-01`));
	const today = new Date();
	let viewYear = $.state($.proxy(initial?.year ?? today.getFullYear()));
	let viewMonth = $.state($.proxy(initial?.month ?? today.getMonth()));
	let root = $.state(void 0);

	$.user_effect(() => {
		const parsed = parse(value());

		if (parsed !== null) {
			$.set(viewYear, parsed.year, true);
			$.set(viewMonth, parsed.month, true);
		}
	});

	const cells = $.derived(() => {
		const first = new Date($.get(viewYear), $.get(viewMonth), 1);
		const start = new Date($.get(viewYear), $.get(viewMonth), 1 - first.getDay());

		return Array.from({ length: 42 }, (_, index) => {
			const date = new Date(start.getFullYear(), start.getMonth(), start.getDate() + index);
			const dateIso = iso(date.getFullYear(), date.getMonth(), date.getDate());

			return {
				iso: dateIso,
				day: date.getDate(),
				inMonth: date.getMonth() === $.get(viewMonth),
				disabled: typeof $$props.min === "string" && $$props.min !== "" && dateIso < $$props.min || typeof $$props.max === "string" && $$props.max !== "" && dateIso > $$props.max
			};
		});
	});

	function move(delta) {
		const next = new Date($.get(viewYear), $.get(viewMonth) + delta, 1);

		$.set(viewYear, next.getFullYear(), true);
		$.set(viewMonth, next.getMonth(), true);
	}

	function select(cell) {
		if (cell.disabled) return;

		value(cell.iso);
		$$props.actions?.change?.({ value: cell.iso });
	}

	function onDayKeydown(event, index) {
		const rowStart = Math.floor(index / 7) * 7;
		let next = index;

		if (event.key === "ArrowRight") next = index + 1; else if (event.key === "ArrowLeft") next = index - 1; else if (event.key === "ArrowDown") next = index + 7; else if (event.key === "ArrowUp") next = index - 7; else if (event.key === "Home") next = rowStart; else if (event.key === "End") next = rowStart + 6; else return;

		const target = $.get(cells)[Math.min($.get(cells).length - 1, Math.max(0, next))];

		if (target === undefined) return;

		event.preventDefault();
		$.get(root)?.querySelector(`[data-date="${target.iso}"]`)?.focus();
	}

	const inlineStyle = $.derived(() => joinDeclarations(
		styleDeclarationsOf($$props.style),
		boxStyleOf({
			width: $$props.width,
			height: $$props.height,
			minWidth: $$props.minWidth,
			minHeight: $$props.minHeight,
			maxWidth: $$props.maxWidth,
			maxHeight: $$props.maxHeight
		}),
		flexItemStyleOf({
			grow: $$props.grow,
			shrink: $$props.shrink,
			basis: $$props.basis,
			alignSelf: $$props.alignSelf,
			order: $$props.order,
			widthPercent: $$props.widthPercent,
			heightPercent: $$props.heightPercent
		})
	));

	var div = root_4();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-calendar',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-x9py1i'
	);

	var div_1 = $.child(div);
	var button = $.child(div_1);
	var span = $.sibling(button, 2);
	var text = $.only_child(span);
	var button_1 = $.sibling(span, 2);

	$.reset(div_1);

	var div_2 = $.sibling(div_1, 2);

	$.each(div_2, 20, () => WEEKDAYS, (weekday) => weekday, ($$anchor, weekday) => {
		var span_1 = root_1();
		var text_1 = $.only_child(span_1, true);

		$.template_effect(() => $.set_text(text_1, weekday));
		$.append($$anchor, span_1);
	});

	$.reset(div_2);

	var div_3 = $.sibling(div_2, 2);

	$.each(div_3, 20, () => [0, 1, 2, 3, 4, 5], (week) => week, ($$anchor, week) => {
		var div_4 = root_3();

		$.each(div_4, 23, () => $.get(cells).slice(week * 7, week * 7 + 7), (cell) => cell.iso, ($$anchor, cell, column) => {
			var button_2 = root_2();
			let classes;
			var text_2 = $.only_child(button_2, true);

			$.template_effect(() => {
				classes = $.set_class(button_2, 1, 'wx-calendar-day svelte-x9py1i', null, classes, {
					'is-outside': !$.get(cell).inMonth,
					'is-selected': $.get(cell).iso === value()
				});

				$.set_attribute(button_2, 'aria-selected', $.get(cell).iso === value());
				$.set_attribute(button_2, 'aria-disabled', $.get(cell).disabled ? "true" : undefined);
				button_2.disabled = $.get(cell).disabled;
				$.set_attribute(button_2, 'data-date', $.get(cell).iso);
				$.set_text(text_2, $.get(cell).day);
			});

			$.delegated('click', button_2, () => select($.get(cell)));
			$.delegated('keydown', button_2, (event) => onDayKeydown(event, week * 7 + $.get(column)));
			$.append($$anchor, button_2);
		});

		$.reset(div_4);
		$.append($$anchor, div_4);
	});

	$.reset(div_3);
	$.reset(div);
	$.bind_this(div, ($$value) => $.set(root, $$value), () => $.get(root));
	$.template_effect(() => $.set_text(text, `${$.get(viewYear) ?? ''} 年 ${$.get(viewMonth) + 1} 月`));
	$.delegated('click', button, () => move(-1));
	$.delegated('click', button_1, () => move(1));
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['click', 'keydown']);
