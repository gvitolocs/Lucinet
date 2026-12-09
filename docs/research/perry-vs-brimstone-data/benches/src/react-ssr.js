import React from 'react';
import { renderToString } from 'react-dom/server.browser';

var t0 = Date.now();

function Cell(props) {
  return React.createElement(
    'td',
    { className: props.active ? 'cell active' : 'cell' },
    props.value
  );
}

function Row(props) {
  var [label] = React.useState('row-' + props.index);
  var cells = [];
  for (var c = 0; c < 5; c++) {
    cells.push(
      React.createElement(Cell, {
        key: c,
        value: props.index * 5 + c,
        active: (props.index + c) % 3 === 0
      })
    );
  }
  return React.createElement(
    'tr',
    { className: props.index % 2 === 0 ? 'even' : 'odd', 'data-label': label },
    cells
  );
}

function Table(props) {
  var rows = [];
  for (var i = 0; i < 300; i++) {
    rows.push(React.createElement(Row, { key: i, index: i }));
  }
  return React.createElement(
    'table',
    { className: 'bench' },
    React.createElement('tbody', null, rows)
  );
}

var totalLength = 0;
for (var i = 0; i < 400; i++) {
  var html = renderToString(React.createElement(Table, { seed: i }));
  totalLength += html.length;
}

var ms = Date.now() - t0;
console.log('RESULT react-ssr ' + totalLength);
console.log('TIME react-ssr ' + ms);
