import 'svelte/internal/init-operations';
import 'svelte/internal/disclose-version';
import * as $ from 'svelte/internal/client';
import { accessibilityAttributes } from "../a2ui/accessibility.js";
import { normalizeChoices } from "./choices.js";
import { boxStyleOf, flexItemStyleOf } from "./layout.js";
import { joinDeclarations, styleDeclarationsOf } from "./style.js";

var rest_excludes = new Set([
	'$$slots',
	'$$events',
	'$$legacy',
	'value',
	'options',
	'placeholder',
	'disabled',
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

var root = $.from_html(`<li class="wx-combobox-empty svelte-1tnbiq3">没有匹配项</li>`);
var root_1 = $.from_html(`<li role="option"> </li>`);
var root_2 = $.from_html(`<ul class="wx-combobox-list svelte-1tnbiq3" role="listbox"><!></ul>`);
var root_3 = $.from_html(`<div><input class="wx-combobox-input svelte-1tnbiq3" role="combobox" aria-autocomplete="list"/> <!></div>`);

export default function Combobox($$anchor, $$props) {
	const id = $.props_id();

	$.push($$props, true);

	let value = $.prop($$props, 'value', 15, ""),
		options = $.prop($$props, 'options', 19, () => []),
		placeholder = $.prop($$props, 'placeholder', 3, "搜索…"),
		disabled = $.prop($$props, 'disabled', 3, false),
		rest = $.rest_props($$props, rest_excludes);

	const listId = `wx-combobox-list-${id}`;
	const choices = $.derived(() => normalizeChoices(options()));
	let open = $.state(false);
	let query = $.state("");
	let activeIndex = $.state(-1);
	let wrapper = $.state(void 0);
	const selected = $.derived(() => $.get(choices).find((choice) => choice.value === value()));

	const filtered = $.derived(() => $.get(choices).filter((choice) => {
		const needle = $.get(query).trim().toLowerCase();

		return needle === "" || choice.label.toLowerCase().includes(needle) || choice.value.toLowerCase().includes(needle);
	}));

	// 关闭时输入框显示当前选中项；打开/输入时保留用户的查询串。
	$.user_effect(() => {
		if ($.get(open)) return;

		const label = $.get(selected)?.label ?? "";

		if ($.get(query) !== label) $.set(query, label, true);
	});

	$.user_effect(() => {
		if (!$.get(open)) return;

		const onPointerDown = (event) => {
			if (!(event.target instanceof Node)) return;
			if ($.get(wrapper)?.contains(event.target) === true) return;

			$.set(open, false);
		};

		document.addEventListener("pointerdown", onPointerDown);

		return () => document.removeEventListener("pointerdown", onPointerDown);
	});

	function choose(index) {
		const choice = $.get(filtered)[index];

		if (choice === undefined || choice.disabled) return;

		value(choice.value);
		$.set(query, choice.label, true);
		$.set(open, false);
		$$props.actions?.change?.({ value: choice.value });
	}

	function move(delta) {
		if ($.get(filtered).length === 0) return;

		let next = $.get(activeIndex);

		for (let step = 0; step < $.get(filtered).length; step += 1) {
			next = (next + delta + $.get(filtered).length) % $.get(filtered).length;

			if ($.get(filtered)[next]?.disabled !== true) {
				$.set(activeIndex, next, true);

				return;
			}
		}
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

	var div = root_3();

	$.attribute_effect(
		div,
		($0) => ({
			...rest,
			class: 'wx-combobox',
			style: $.get(inlineStyle),
			...$0
		}),
		[() => accessibilityAttributes($$props.a11y)],
		void 0,
		void 0,
		'svelte-1tnbiq3'
	);

	var input = $.child(div);

	$.remove_input_defaults(input);

	var node = $.sibling(input, 2);

	{
		var consequent_1 = ($$anchor) => {
			var ul = root_2();
			var node_1 = $.child(ul);

			{
				var consequent = ($$anchor) => {
					var li = root();

					$.append($$anchor, li);
				};

				var alternate = ($$anchor) => {
					var fragment = $.comment();
					var node_2 = $.first_child(fragment);

					$.each(node_2, 19, () => $.get(filtered), (choice) => choice.value, ($$anchor, choice, index) => {
						var li_1 = root_1();
						let classes;
						var text = $.only_child(li_1, true);

						$.template_effect(() => {
							$.set_attribute(li_1, 'id', `${listId}-${$.get(index)}`);
							classes = $.set_class(li_1, 1, 'wx-combobox-option svelte-1tnbiq3', null, classes, { 'is-active': $.get(index) === $.get(activeIndex) });
							$.set_attribute(li_1, 'aria-selected', $.get(choice).value === value());
							$.set_attribute(li_1, 'aria-disabled', $.get(choice).disabled ? "true" : undefined);
							$.set_attribute(li_1, 'data-combobox-value', $.get(choice).value);
							$.set_text(text, $.get(choice).label);
						});

						$.delegated('pointerdown', li_1, (event) => {
							event.preventDefault();
							choose($.get(index));
						});

						$.append($$anchor, li_1);
					});

					$.append($$anchor, fragment);
				};

				$.if(node_1, ($$render) => {
					if ($.get(filtered).length === 0) $$render(consequent); else $$render(alternate, -1);
				});
			}

			$.reset(ul);
			$.template_effect(() => $.set_attribute(ul, 'id', listId));
			$.append($$anchor, ul);
		};

		$.if(node, ($$render) => {
			if ($.get(open)) $$render(consequent_1);
		});
	}

	$.reset(div);
	$.bind_this(div, ($$value) => $.set(wrapper, $$value), () => $.get(wrapper));

	$.template_effect(() => {
		$.set_attribute(input, 'aria-expanded', $.get(open));
		$.set_attribute(input, 'aria-controls', listId);
		$.set_attribute(input, 'aria-activedescendant', $.get(activeIndex) >= 0 ? `${listId}-${$.get(activeIndex)}` : undefined);
		$.set_attribute(input, 'placeholder', placeholder());
		input.disabled = disabled();
		$.set_value(input, $.get(query));
	});

	$.event('focus', input, () => $.set(open, true));

	$.delegated('input', input, (event) => {
		$.set(query, event.currentTarget.value, true);
		$.set(open, true);
		$.set(activeIndex, 0);
	});

	$.delegated('keydown', input, (event) => {
		if (event.key === "ArrowDown") {
			event.preventDefault();
			$.set(open, true);
			move(1);
		} else if (event.key === "ArrowUp") {
			event.preventDefault();
			$.set(open, true);
			move(-1);
		} else if (event.key === "Enter") {
			event.preventDefault();

			if ($.get(open) && $.get(activeIndex) >= 0) choose($.get(activeIndex));
		} else if (event.key === "Escape") {
			$.set(open, false);
		}
	});

	$.append($$anchor, div);
	$.pop();
}

$.delegate(['input', 'keydown', 'pointerdown']);
