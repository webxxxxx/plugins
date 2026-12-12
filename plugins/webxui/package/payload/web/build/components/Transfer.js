import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'items',
	'value',
	'titles',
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

var root = $.from_html(`<li><label><input type="checkbox" class="svelte-18cju17"/> <span> </span></label></li>`);
var root_1 = $.from_html(`<li class="wx-transfer-empty svelte-18cju17">暂无</li>`);
var root_2 = $.from_html(`<div><section class="wx-transfer-panel svelte-18cju17"><header class="svelte-18cju17"><span> </span><span class="wx-transfer-count"> </span></header> <ul class="svelte-18cju17"></ul></section> <div class="wx-transfer-actions svelte-18cju17"><button type="button" aria-label="移到右侧" class="svelte-18cju17">›</button> <button type="button" aria-label="移到左侧" class="svelte-18cju17">‹</button></div> <section class="wx-transfer-panel svelte-18cju17"><header class="svelte-18cju17"><span> </span><span class="wx-transfer-count"> </span></header> <ul class="svelte-18cju17"></ul></section></div>`);

export default function Transfer($$anchor, $$props) {
	$.push($$props, true);

	let items = $.prop($$props, 'items', 19, () => []),
		value = $.prop($$props, 'value', 31, () => $.proxy([])),
		titles = $.prop($$props, 'titles', 19, () => ["可选", "已选"]),
		rest = $.rest_props($$props, rest_excludes);

	const choices = $.derived(() => {
		if (!Array.isArray(items())) return [];

		return items().flatMap((entry, index) => {
			if (typeof entry === "string") return [{ key: entry, label: entry, disabled: false }];
			if (typeof entry !== "object" || entry === null) return [];

			const record = entry;
			const key = record.key ?? record.value;

			if (typeof key !== "string") return [];

			return [
				{
					key,
					label: typeof record.label === "string" ? record.label : key,
					disabled: record.disabled === true
				}
			];
		});
	});

	const knownKeys = $.derived(() => new Set($.get(choices).map((choice) => choice.key)));
	const selectedKeys = $.derived(() => (Array.isArray(value()) ? value().map(String) : []).filter((key) => $.get(knownKeys).has(key)));

	const labels = $.derived(() => Array.isArray(titles()) && titles().length >= 2
		? [String(titles()[0]), String(titles()[1])]
		: ["可选", "已选"]);

	let leftPicked = $.state($.proxy([]));
	let rightPicked = $.state($.proxy([]));
	const left = $.derived(() => $.get(choices).filter((choice) => !$.get(selectedKeys).includes(choice.key)));
	const right = $.derived(() => $.get(choices).filter((choice) => $.get(selectedKeys).includes(choice.key)));

	function emit(next) {
		const clean = next.filter((key) => $.get(knownKeys).has(key));

		value(clean);
		$.set(leftPicked, [], true);
		$.set(rightPicked, [], true);
		$$props.actions?.change?.({ value: clean });
	}

	function moveRight() {
		const add = $.get(leftPicked).filter((key) => !$.get(selectedKeys).includes(key));

		if (add.length === 0) return;

		emit([...$.get(selectedKeys), ...add]);
	}

	function moveLeft() {
		if ($.get(rightPicked).length === 0) return;

		emit($.get(selectedKeys).filter((key) => !$.get(rightPicked).includes(key)));
	}

	function toggle(list, key) {
		return list.includes(key) ? list.filter((item) => item !== key) : [...list, key];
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

	var div = root_2();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-transfer',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-18cju17'
	);

	var section = $.child(div);
	var header = $.child(section);
	var span = $.child(header);
	var text = $.only_child(span, true);
	var span_1 = $.sibling(span);
	var text_1 = $.only_child(span_1, true);

	$.reset(header);

	var ul = $.sibling(header, 2);

	$.each(
		ul,
		21,
		() => $.get(left),
		(choice) => choice.key,
		($$anchor, choice) => {
			var li = root();
			var label = $.child(li);
			let classes;
			var input = $.child(label);

			$.remove_input_defaults(input);

			var span_2 = $.sibling(input, 2);
			var text_2 = $.only_child(span_2, true);

			$.reset(label);
			$.reset(li);

			$.template_effect(
				($0) => {
					classes = $.set_class(label, 1, 'wx-transfer-item svelte-18cju17', null, classes, { 'is-disabled': $.get(choice).disabled });
					$.set_checked(input, $0);
					input.disabled = $.get(choice).disabled;
					$.set_text(text_2, $.get(choice).label);
				},
				[() => $.get(leftPicked).includes($.get(choice).key)]
			);

			$.delegated('change', input, () => $.set(leftPicked, toggle($.get(leftPicked), $.get(choice).key), true));
			$.append($$anchor, li);
		},
		($$anchor) => {
			var li_1 = root_1();

			$.append($$anchor, li_1);
		}
	);

	$.reset(ul);
	$.reset(section);

	var div_1 = $.sibling(section, 2);
	var button = $.child(div_1);
	var button_1 = $.sibling(button, 2);

	$.reset(div_1);

	var section_1 = $.sibling(div_1, 2);
	var header_1 = $.child(section_1);
	var span_3 = $.child(header_1);
	var text_3 = $.only_child(span_3, true);
	var span_4 = $.sibling(span_3);
	var text_4 = $.only_child(span_4, true);

	$.reset(header_1);

	var ul_1 = $.sibling(header_1, 2);

	$.each(
		ul_1,
		21,
		() => $.get(right),
		(choice) => choice.key,
		($$anchor, choice) => {
			var li_2 = root();
			var label_1 = $.child(li_2);
			let classes_1;
			var input_1 = $.child(label_1);

			$.remove_input_defaults(input_1);

			var span_5 = $.sibling(input_1, 2);
			var text_5 = $.only_child(span_5, true);

			$.reset(label_1);
			$.reset(li_2);

			$.template_effect(
				($0) => {
					classes_1 = $.set_class(label_1, 1, 'wx-transfer-item svelte-18cju17', null, classes_1, { 'is-disabled': $.get(choice).disabled });
					$.set_checked(input_1, $0);
					input_1.disabled = $.get(choice).disabled;
					$.set_text(text_5, $.get(choice).label);
				},
				[() => $.get(rightPicked).includes($.get(choice).key)]
			);

			$.delegated('change', input_1, () => $.set(rightPicked, toggle($.get(rightPicked), $.get(choice).key), true));
			$.append($$anchor, li_2);
		},
		($$anchor) => {
			var li_3 = root_1();

			$.append($$anchor, li_3);
		}
	);

	$.reset(ul_1);
	$.reset(section_1);
	$.reset(div);

	$.template_effect(() => {
		$.set_text(text, $.get(labels)[0]);
		$.set_text(text_1, $.get(left).length);
		button.disabled = $.get(leftPicked).length === 0;
		button_1.disabled = $.get(rightPicked).length === 0;
		$.set_text(text_3, $.get(labels)[1]);
		$.set_text(text_4, $.get(right).length);
	});

	$.delegated('click', button, moveRight);
	$.delegated('click', button_1, moveLeft);
	$.append($$anchor, div);
	$.pop();
}

$.delegate(['change', 'click']);
